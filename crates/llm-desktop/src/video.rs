//! The picture of a music video. The bundled ffmpeg decodes it, on the graphics card where it
//! can, in a program of its own that is only there while the picture is shown. Its frames go
//! to the graphics card as they are and are turned into colours there.
use std::cell::RefCell;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glow::HasContext;
use slint::{ComponentHandle, GraphicsAPI, Image, RenderingState};

use crate::stage::{Scene, Stage};
use crate::{on_ui, Back, S};

/// Frames that are taken from ffmpeg before they are due.
const AHEAD: usize = 3;

struct Frame {
    data: Vec<u8>,
    w: u32,
    h: u32,
}

#[derive(Default)]
struct Shared {
    /// The frame to show next, and room of frames that were shown.
    due: Mutex<Option<Frame>>,
    spare: Mutex<Vec<Vec<u8>>>,
    child: Mutex<Option<Child>>,
    stop: AtomicBool,
    shown: AtomicU64,
    late: AtomicU64,
    /// Sum of how far the shown frames were from the sound, in microseconds.
    off: AtomicU64,
}

/// The picture of one song from one place on; another place starts another one.
pub struct Video {
    /// Tells it from the others.
    pub turn: u64,
    shared: Arc<Shared>,
}

impl Drop for Video {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(mut c) = self.shared.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let n = self.shared.shown.load(Relaxed).max(1);
        if std::env::var_os("LUNAR_TRACE").is_some() {
            eprintln!(
                "video: {} shown, {} late, {:.1} ms from the sound",
                self.shared.shown.load(Relaxed),
                self.shared.late.load(Relaxed),
                self.shared.off.load(Relaxed) as f64 / n as f64 / 1000.
            );
        }
    }
}

/// The place in the sound, evenly. The engine only knows it in steps, as long as what it hands
/// to the speakers at a time; those are longer than a frame at sixty a second.
struct Even {
    raw: f64,
    /// When that last moved on, and when it was last asked, in seconds.
    moved: f64,
    asked: f64,
    at: f64,
}

impl Even {
    fn new(raw: f64, now: f64) -> Self {
        Self {
            raw,
            moved: now,
            asked: now,
            at: raw,
        }
    }

    /// `rate` is the speed, and 0 while it is paused.
    fn read(&mut self, raw: f64, now: f64, rate: f64) -> f64 {
        let fresh = raw != self.raw;
        if fresh {
            (self.raw, self.moved) = (raw, now);
        }
        // Without news for long the sound has stopped for want of data.
        if now - self.moved < 0.25 {
            self.at += (now - self.asked) * rate;
        }
        self.asked = now;
        let off = raw - self.at;
        if rate == 0. || off.abs() > 0.3 {
            self.at = raw;
        } else if fresh {
            // A step is seen late but never early, so the foremost ones are right.
            self.at += off * if off > 0. { 0.5 } else { 0.05 };
        }
        self.at
    }
}

impl Video {
    /// `want` is the lines and the most frames a second.
    pub fn start(back: &Arc<Back>, id: &str, want: (u32, u32)) -> Self {
        static TURNS: AtomicU64 = AtomicU64::new(0);
        let turn = TURNS.fetch_add(1, Relaxed);
        let shared = Arc::new(Shared::default());
        let (mine, back, song) = (shared.clone(), back.clone(), id.to_string());
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                if let Err(e) = run(&mine, &back, &song, want) {
                    eprintln!("video: {e}");
                }
                if !mine.stop.load(Relaxed) {
                    on_ui(move |a| a.picture_failed(turn));
                }
            })
            .expect("thread");
        Self { turn, shared }
    }

    /// Whether there is a frame to show.
    pub fn due(&self) -> bool {
        self.shared.due.lock().unwrap().is_some()
    }
}

fn run(
    shared: &Arc<Shared>,
    back: &Arc<Back>,
    id: &str,
    (tall, most): (u32, u32),
) -> Result<(), String> {
    let asked = Instant::now();
    let engine = back.engine.as_ref().ok_or("no sound")?;
    let resolver = back.direct.as_ref().ok_or("no resolver")?;
    let v = choose(&resolver.videos(id)?, tall)?;
    let feed = {
        let (all_of, id, format) = (back.clone(), id.to_string(), v.format_id.clone());
        let again = move || {
            let all = all_of.direct.as_ref()?.videos_anew(&id).ok()?;
            Some(all.iter().find(|v| v.format_id == format)?.url.clone())
        };
        let start = crate::feed::Feed::start(v.url.clone(), Arc::new(again));
        back.rt.block_on(start)?
    };
    let clock = || {
        let s = engine.snapshot();
        let here = engine.source_id().is_some_and(|s| s == id);
        (
            here,
            s.position_secs - engine.output_delay(),
            !engine.is_paused_intent(),
        )
    };
    let trace = std::env::var_os("LUNAR_TRACE").is_some();
    let size = (v.width * v.height + v.width.div_ceil(2) * v.height.div_ceil(2) * 2) as usize;
    let fps = v.fps.clamp(1., most.max(1) as f64);
    let threads = if v.height >= 1000 && fps > 35. {
        "2"
    } else {
        "1"
    };
    // How long ffmpeg takes to its first frame; it starts so much ahead of the sound.
    let mut lead = if v.height >= 1000 && fps > 35. {
        1.3
    } else {
        1.
    };
    'again: while !shared.stop.load(Relaxed) {
        let (here, now, plays) = clock();
        let from = if plays { now + lead } else { now }.max(0.);
        let begun = Instant::now();
        if !here {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let mut cmd = Command::new(llm_ytm::resolve_bundled_tool("ffmpeg"));
        cmd.args(["-v", "error", "-nostdin", "-threads", threads]);
        if let Ok(how) = std::env::var("LUNAR_HWACCEL") {
            cmd.args(["-hwaccel", &how]);
        }
        cmd.args(["-ss", &format!("{from:.3}"), "-i", &feed.url, "-an"]);
        cmd.args(["-r", &fps.to_string(), "-pix_fmt", "yuv420p"]);
        cmd.args(["-f", "rawvideo", "pipe:1"]);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped());
        if !trace {
            // It complains whenever it is stopped.
            cmd.stderr(Stdio::null());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("ffmpeg: {e}"))?;
        let mut out = child.stdout.take().ok_or("no pipe")?;
        #[cfg(target_os = "linux")]
        unsafe {
            // Whole frames at once instead of 64 KiB at a time.
            use std::os::fd::AsRawFd;
            libc::fcntl(out.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20);
        }
        *shared.child.lock().unwrap() = Some(child);
        if shared.stop.load(Relaxed) {
            break;
        }
        let (mut n, mut last) = (0u64, now);
        let mut even = Even::new(now, begun.elapsed().as_secs_f64());
        loop {
            let mut data = shared.spare.lock().unwrap().pop().unwrap_or_default();
            data.resize(size, 0);
            if out.read_exact(&mut data).is_err() {
                // The end of the picture; the sound may go on or be moved back.
                if let Some(mut c) = shared.child.lock().unwrap().take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                loop {
                    std::thread::sleep(Duration::from_millis(200));
                    let (here, at, _) = clock();
                    if shared.stop.load(Relaxed) {
                        return Ok(());
                    }
                    if !here {
                        continue 'again;
                    }
                    if at < from + n as f64 / fps - 1. {
                        continue 'again;
                    }
                }
            }
            if n == 0 {
                // Keep a small margin so the next seek's first frames arrive ahead of the clock.
                lead = (begun.elapsed().as_secs_f64() + 0.15).min(4.);
            }
            if n == 0 && trace {
                eprintln!(
                    "video: {}x{} {fps} {}, first frame after {:.2} s, {lead:.2} s of it ffmpeg, sound {:.0} ms behind",
                    v.width,
                    v.height,
                    v.vcodec,
                    asked.elapsed().as_secs_f64(),
                    engine.output_delay() * 1000.
                );
            }
            let due = from + n as f64 / fps;
            n += 1;
            // Waits for the sound; without any it looks only now and then.
            let gap = loop {
                if shared.stop.load(Relaxed) {
                    return Ok(());
                }
                let (here, at, plays) = clock();
                let rate = f32::from_bits(back.speed_bits.load(Relaxed)) as f64;
                let rate = if plays { rate } else { 0. };
                let gap = due - even.read(at, begun.elapsed().as_secs_f64(), rate);
                let returned = at < last - 0.2;
                last = at;
                if !here || returned || gap < -6. || gap > 6. {
                    // Moved to another place.
                    if let Some(mut c) = shared.child.lock().unwrap().take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    continue 'again;
                }
                if gap <= 0.004 {
                    break gap;
                }
                let wait = if plays {
                    (gap / rate.max(0.1)).min(0.02)
                } else {
                    0.1
                };
                std::thread::sleep(Duration::from_secs_f64(wait));
            };
            if gap < -1.5 / fps {
                shared.late.fetch_add(1, Relaxed);
                keep(shared, data);
                continue;
            }
            shared.shown.fetch_add(1, Relaxed);
            shared.off.fetch_add((gap.abs() * 1e6) as u64, Relaxed);
            let (w, h) = (v.width, v.height);
            let old = shared.due.lock().unwrap().replace(Frame { data, w, h });
            if let Some(f) = old {
                keep(shared, f.data);
            }
            on_ui(|a| a.picture_came());
        }
    }
    Ok(())
}

/// The smallest picture that fills `tall` lines, or else the largest.
fn choose(all: &[llm_ytm::VideoStream], tall: u32) -> Result<llm_ytm::VideoStream, String> {
    // Wide films have fewer lines than their name says, so the width counts.
    let lines = |v: &llm_ytm::VideoStream| v.height.max(v.width * 9 / 16);
    let codec = |v: &llm_ytm::VideoStream| {
        if v.vcodec == "vp9" || v.vcodec.starts_with("vp09.00") {
            0
        } else if v.vcodec.starts_with("avc1") {
            1
        } else {
            2
        }
    };
    all.iter()
        .filter(|v| lines(v) >= tall && lines(v) <= 1100)
        .min_by_key(|v| (lines(v), codec(v)))
        .or_else(|| {
            all.iter()
                .filter(|v| lines(v) <= 1100)
                .max_by_key(|v| (lines(v), 2 - codec(v)))
        })
        .cloned()
        .ok_or_else(|| "no picture".into())
}

fn keep(shared: &Shared, data: Vec<u8>) {
    let mut s = shared.spare.lock().unwrap();
    if s.len() < AHEAD {
        s.push(data);
    }
}

/// What the graphics card holds for the picture.
struct Card {
    gl: Rc<glow::Context>,
    program: glow::Program,
    vertices: glow::Buffer,
    array: Option<glow::VertexArray>,
    planes: [glow::Texture; 3],
    out: glow::Texture,
    frame: glow::Framebuffer,
    size: (u32, u32),
    corner: f32,
}

const VERTEX: &str = "#version 100
attribute vec2 p; varying vec2 t;
void main() { t = p; gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }";
/// BT.709 with the usual narrow range, and round corners as the cover has them.
const FRAGMENT: &str = "#version 100
precision highp float;
varying vec2 t; uniform sampler2D y; uniform sampler2D u; uniform sampler2D v; uniform vec3 s;
void main() {
    float l = 1.16438 * (texture2D(y, t).r - 0.0627);
    vec2 c = vec2(texture2D(u, t).r, texture2D(v, t).r) - 0.502;
    vec3 o = vec3(l + 1.79274 * c.y, l - 0.21325 * c.x - 0.53291 * c.y, l + 2.11240 * c.x);
    vec2 q = abs(t - 0.5) * s.xy - s.xy * 0.5 + s.z;
    float a = s.z > 0.0 ? clamp(0.5 - (length(max(q, 0.0)) - s.z), 0.0, 1.0) : 1.0;
    gl_FragColor = vec4(clamp(o, 0.0, 1.0) * a, a);
}";

impl Card {
    unsafe fn new(gl: Rc<glow::Context>) -> Result<Self, String> {
        let program = crate::stage::program(&gl, VERTEX, FRAGMENT, &["p"])?;
        let vertices = gl.create_buffer()?;
        let was = gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING);
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertices));
        let corners: [f32; 8] = [0., 0., 1., 0., 0., 1., 1., 1.];
        let bytes = std::slice::from_raw_parts(corners.as_ptr().cast::<u8>(), 32);
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
        gl.bind_buffer(glow::ARRAY_BUFFER, was);
        Ok(Self {
            program,
            vertices,
            array: gl.create_vertex_array().ok(),
            planes: [
                gl.create_texture()?,
                gl.create_texture()?,
                gl.create_texture()?,
            ],
            out: gl.create_texture()?,
            frame: gl.create_framebuffer()?,
            size: (0, 0),
            corner: 0.,
            gl,
        })
    }

    /// Draws the frame, or the last one again; whether the picture has another size than before.
    unsafe fn draw(&mut self, f: Option<&Frame>, corner: f32) -> bool {
        let gl = &self.gl;
        let program = gl.get_parameter_i32(glow::CURRENT_PROGRAM);
        let target = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
        let buffer = gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING);
        let array = self
            .array
            .and_then(|_| gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING));
        let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
        let mut view = [0; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut view);
        let on = [
            glow::BLEND,
            glow::SCISSOR_TEST,
            glow::STENCIL_TEST,
            glow::CULL_FACE,
        ]
        .map(|k| (k, gl.is_enabled(k)));
        on.iter().for_each(|(k, _)| gl.disable(*k));

        let size = f.map_or(self.size, |f| (f.w, f.h));
        let (w, h) = (size.0 as i32, size.1 as i32);
        let fresh = self.size != size;
        self.corner = corner;
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        let kind = glow::LUMINANCE;
        let (y, c) = f.map_or((&[][..], &[][..]), |f| f.data.split_at((w * h) as usize));
        let (u, v) = c.split_at(c.len() / 2);
        for (i, w, h, d) in [
            (0, w, h, y),
            (1, (w + 1) / 2, (h + 1) / 2, u),
            (2, (w + 1) / 2, (h + 1) / 2, v),
        ] {
            gl.active_texture(glow::TEXTURE0 + i);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.planes[i as usize]));
            if f.is_none() {
                continue;
            }
            let d = glow::PixelUnpackData::Slice(Some(d));
            if fresh {
                let k = kind as i32;
                smooth(gl);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    k,
                    w,
                    h,
                    0,
                    kind,
                    glow::UNSIGNED_BYTE,
                    d,
                );
            } else {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    w,
                    h,
                    kind,
                    glow::UNSIGNED_BYTE,
                    d,
                );
            }
        }
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.frame));
        if fresh {
            gl.active_texture(glow::TEXTURE3);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.out));
            smooth(gl);
            let (rgba, none) = (glow::RGBA, glow::PixelUnpackData::Slice(None));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                rgba as i32,
                w,
                h,
                0,
                rgba,
                glow::UNSIGNED_BYTE,
                none,
            );
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.out),
                0,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            self.size = size;
        }
        gl.viewport(0, 0, w, h);
        gl.use_program(Some(self.program));
        let at = |n| gl.get_uniform_location(self.program, n);
        gl.uniform_1_i32(at("y").as_ref(), 0);
        gl.uniform_1_i32(at("u").as_ref(), 1);
        gl.uniform_1_i32(at("v").as_ref(), 2);
        gl.uniform_3_f32(at("s").as_ref(), w as f32, h as f32, corner * w as f32);
        if self.array.is_some() {
            gl.bind_vertex_array(self.array);
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vertices));
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

        for i in [2, 1, 0] {
            gl.active_texture(glow::TEXTURE0 + i);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        gl.active_texture(unit as u32);
        if self.array.is_some() {
            gl.bind_vertex_array(array);
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, buffer);
        gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        gl.viewport(view[0], view[1], view[2], view[3]);
        gl.use_program(std::num::NonZeroU32::new(program as u32).map(glow::NativeProgram));
        on.iter().filter(|o| o.1).for_each(|(k, _)| gl.enable(*k));
        fresh
    }
}

pub unsafe fn smooth(gl: &glow::Context) {
    for (k, v) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
    }
}

impl Drop for Card {
    /// Only while the window's context is the current one.
    fn drop(&mut self) {
        unsafe {
            let gl = &self.gl;
            gl.delete_program(self.program);
            gl.delete_buffer(self.vertices);
            if let Some(a) = self.array {
                gl.delete_vertex_array(a);
            }
            for t in self.planes.into_iter().chain([self.out]) {
                gl.delete_texture(t);
            }
            gl.delete_framebuffer(self.frame);
        }
    }
}

/// Lets the window take frames of the picture and what moves behind the player, from the first
/// time one of them is wanted on.
pub fn attach(
    ui: &crate::Main,
    now: &Rc<RefCell<Option<Video>>>,
    scene: &Rc<RefCell<Scene>>,
) -> Result<(), String> {
    let (weak, now, scene) = (ui.as_weak(), now.clone(), scene.clone());
    let mut gl: Option<Rc<glow::Context>> = None;
    let mut card: Option<Card> = None;
    let mut stage: Option<Stage> = None;
    let mut broken = false;
    ui.window()
        .set_rendering_notifier(move |state, api| match state {
            RenderingState::RenderingSetup | RenderingState::BeforeRendering => {
                if gl.is_none() {
                    if let GraphicsAPI::NativeOpenGL { get_proc_address } = api {
                        gl = Some(Rc::new(unsafe {
                            glow::Context::from_loader_function_cstr(|n| get_proc_address(n))
                        }));
                    }
                }
                let Some(ui) = weak.upgrade() else { return };
                let Some(gl) = &gl else {
                    scene.borrow_mut().broken = true;
                    return;
                };
                if matches!(state, RenderingState::RenderingSetup) {
                    return;
                }
                moving(gl, &ui, &mut stage, &scene);
                if !broken {
                    broken = picture(gl, &ui, &mut card, &now).is_err();
                }
            }
            RenderingState::RenderingTeardown => {
                (card, stage, gl) = (None, None, None);
                if let Some(ui) = weak.upgrade() {
                    ui.global::<S>().set_stage(Image::default());
                }
            }
            _ => {}
        })
        .map_err(|e| format!("{e:?}"))
}

fn borrowed(texture: glow::Texture, size: (u32, u32)) -> Image {
    unsafe {
        slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(texture.0, size.into()).build()
    }
}

/// The bars, if they moved.
fn moving(
    gl: &Rc<glow::Context>,
    ui: &crate::Main,
    stage: &mut Option<Stage>,
    scene: &RefCell<Scene>,
) {
    let mut scene = scene.borrow_mut();
    let s = ui.global::<S>();
    if scene.over {
        scene.over = false;
        if stage.take().is_some() {
            s.set_stage(Image::default());
        }
    }
    if !scene.waits() || scene.broken {
        return;
    }
    if stage.is_none() {
        match unsafe { Stage::new(gl.clone()) } {
            Ok(made) => *stage = Some(made),
            Err(e) => {
                eprintln!("bars: {e}");
                scene.broken = true;
                return;
            }
        }
    }
    let Some(c) = stage else { return };
    if unsafe { c.draw(&mut scene, ui.window().size()) } {
        s.set_stage(borrowed(c.out(), c.size));
        let k = ui.window().scale_factor();
        s.set_stage_w(c.size.0 as f32 / k);
        s.set_stage_h(c.size.1 as f32 / k);
    }
}

/// The frame of the video that is due.
fn picture(
    gl: &Rc<glow::Context>,
    ui: &crate::Main,
    card: &mut Option<Card>,
    now: &RefCell<Option<Video>>,
) -> Result<(), ()> {
    let s = ui.global::<S>();
    let corner = if s.get_film() {
        0.
    } else {
        s.get_video_corner()
    };
    let shared = now.borrow().as_ref().map(|v| v.shared.clone());
    let due = shared.as_ref().and_then(|s| s.due.lock().unwrap().take());
    let (Some(shared), Some(f)) = (shared, due) else {
        match card {
            Some(_) if !s.get_has_video() => {
                s.set_video(Image::default());
                *card = None;
            }
            // Into the theater or out of it between two frames.
            Some(c) if c.corner != corner => {
                unsafe { c.draw(None, corner) };
            }
            _ => {}
        }
        return Ok(());
    };
    if card.is_none() {
        let made = unsafe { Card::new(gl.clone()) };
        *card = Some(made.map_err(|e| eprintln!("video: {e}"))?);
    }
    let c = card.as_mut().unwrap();
    if unsafe { c.draw(Some(&f), corner) } || !s.get_has_video() {
        s.set_video(borrowed(c.out, (f.w, f.h)));
        // The same picture in another size may be a line higher; its frame stays as it is.
        let aspect = f.w as f32 / f.h as f32;
        if !s.get_has_video() || (aspect / s.get_video_aspect() - 1.).abs() > 0.02 {
            s.set_video_aspect(aspect);
        }
        s.set_has_video(true);
        s.set_video_waits(false);
        on_ui(|a| a.video_shadow());
    }
    keep(&shared, f.data);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{choose, Even};
    use llm_ytm::VideoStream;

    fn v(width: u32, height: u32, vcodec: &str) -> VideoStream {
        VideoStream {
            format_id: String::new(),
            url: String::new(),
            width,
            height,
            fps: 24.,
            vcodec: vcodec.into(),
        }
    }

    #[test]
    fn makes_steps_even() {
        // Steps of 43 ms, looked at every 7 ms, from the third second on.
        let mut even = Even::new(3., 0.);
        let mut last = 3.;
        for i in 1..1000 {
            let now = i as f64 * 0.007;
            let raw = 3. + (now / 0.043).floor() * 0.043;
            let at = even.read(raw, now, 1.);
            if i > 200 {
                assert!((at - last - 0.007).abs() < 0.004, "{}", at - last);
                assert!((at - 3. - now).abs() < 0.02, "{}", at - 3. - now);
            }
            last = at;
        }
        // Another place, a pause, and sound that does not come.
        assert_eq!(even.read(60., 7.1, 1.), 60.);
        assert_eq!(even.read(60.02, 7.2, 0.), 60.02);
        let stuck = (1..100).map(|i| even.read(60.02, 7.2 + i as f64 * 0.02, 1.));
        assert!(stuck.last().unwrap() < 60.35);
    }

    #[test]
    fn takes_the_size_that_was_wanted() {
        let all = [
            v(1920, 1080, "avc1.640028"),
            v(1920, 1080, "vp9"),
            v(1280, 720, "vp9.2"),
            v(1280, 720, "avc1.4d401f"),
            v(640, 360, "vp9"),
            v(3840, 2160, "vp9"),
        ];
        let got = |tall| choose(&all, tall).map(|v| (v.height, v.vcodec)).unwrap();
        assert_eq!(got(360), (360, "vp9".into()));
        // The one with more colours would need others than the shader knows.
        assert_eq!(got(480), (720, "avc1.4d401f".into()));
        assert_eq!(got(1080), (1080, "vp9".into()));
        // A wide film has fewer lines than its name says.
        assert_eq!(choose(&[v(1920, 800, "vp9")], 1080).unwrap().height, 800);
        // The largest where there are not so many.
        assert_eq!(choose(&all[4..], 1080).unwrap().height, 360);
        assert!(choose(&[], 360).is_err());
    }
}
