//! What moves behind the player, drawn straight on the graphics card into one picture:
//! the glow of the floor, the bars or the wave, and the motes. Handing Slint an outline for every
//! frame means writing it as text, reading it back and cutting it into triangles sixty times a
//! second; here a shader is told a few numbers per bar.
use glow::HasContext;

use crate::viz::{Frame, Paint, POINTS};

/// Position, place within the shape, and what the shape is.
const FLOATS: usize = 11;
const FLOOR: f32 = 0.;
const BAR: f32 = 1.;
const MOTE: f32 = 2.;
const WAVE: f32 = 3.;

/// What the next picture shows; in pixels of the screen.
#[derive(Default)]
pub struct Scene {
    corners: Vec<f32>,
    size: (u32, u32),
    /// Of the bars from the bottom up, or of the wave's layers; and of the floor and the motes.
    inks: [[f32; 4]; 3],
    ground: [f32; 3],
    /// How much of the height the colours of the bars span, and where the middle one is.
    span: (f32, f32),
    pub light: bool,
    due: bool,
    /// It cannot be drawn here, and Slint has to do it.
    pub broken: bool,
    /// The player was left.
    pub over: bool,
}

impl Scene {
    pub fn inks(&mut self, inks: [Paint; 3], ground: [u8; 3]) {
        self.inks = inks.map(|(r, g, b, a)| {
            let [r, g, b] = [r, g, b].map(|v| f32::from(v) / 255. * a);
            [r, g, b, a]
        });
        self.ground = ground.map(|v| f32::from(v) / 255.);
    }

    /// A box from (x0, y0) to (x1, y1) with what the shader needs for `kind`.
    fn quad(
        &mut self,
        kind: f32,
        [x0, y0, x1, y1]: [f32; 4],
        from: [f32; 2],
        to: [f32; 2],
        more: [f32; 6],
    ) {
        for (x, y) in [(0, 0), (1, 0), (0, 1), (0, 1), (1, 0), (1, 1)] {
            let at = [if x == 0 { x0 } else { x1 }, if y == 0 { y0 } else { y1 }];
            let place = [
                if x == 0 { from[0] } else { to[0] },
                if y == 0 { from[1] } else { to[1] },
            ];
            self.corners.extend(at);
            self.corners.extend(place);
            self.corners.push(kind);
            self.corners.extend(more);
        }
    }

    /// Takes over a frame of an area of `w` x `h`; `scale` turns its pixels into the screen's.
    /// `strength` is that of the canvas, `high` and `top` as in the settings.
    pub fn show(
        &mut self,
        f: &Frame,
        (w, h): (f32, f32),
        scale: f32,
        strength: f32,
        (high, top): (f32, f32),
    ) {
        self.corners.clear();
        self.size = (
            (w * scale).round().max(1.) as u32,
            (h * scale).round().max(1.) as u32,
        );
        self.span = (h * high * scale, top);
        (self.due, self.over) = (true, false);
        let k = scale;
        if f.floor > 0. {
            let all = [0., h * 0.82 * k, w * k, h * k];
            let a = f.floor * strength;
            self.quad(FLOOR, all, [0., 1.], [0., 0.], [a, 0., 0., 0., 0., 0.]);
        }
        if let Some(layers) = &f.wave {
            let (top, tall) = (h * 0.72 * k, h * 0.28 * k);
            let step = w * k / (POINTS - 1) as f32;
            for (l, y) in layers.iter().enumerate() {
                for i in 0..POINTS - 1 {
                    let (before, a, b, after) = (
                        y[i.saturating_sub(1)],
                        y[i],
                        y[i + 1],
                        y[(i + 2).min(POINTS - 1)],
                    );
                    // The curve through the points, whose way across is even, as a polynomial.
                    let (c, d) = (a + (b - before) / 6., b - (after - a) / 6.);
                    let x = i as f32 * step;
                    let poly = [a, 3. * (c - a), 3. * (a - 2. * c + d), b - a + 3. * (c - d)];
                    let [p, q, r, s] = poly.map(|v| v * k);
                    self.quad(
                        WAVE,
                        [x, top, x + step, top + tall],
                        [0., 0.],
                        [1., tall],
                        [p, q, r, s, step, l as f32 + tall.round() * 4.],
                    );
                }
            }
        }
        for &(x0, x1, y0, r) in &f.bars {
            let half = (x1 - x0) / 2. * k;
            let (left, right, tall) = (x0 * k - 1., x1 * k + 1., (h - y0) * k);
            // Across from the middle, and up from the bottom.
            self.quad(
                BAR,
                [left, h * k - tall - 1., right, h * k],
                [-half - 1., tall + 1.],
                [half + 1., 0.],
                [half, tall, r * k, 0., 0., 0.],
            );
        }
        for &(x, y, r, a) in &f.motes {
            let (x, y, r) = (x * k, y * k, r * k);
            let e = r + 1.;
            self.quad(
                MOTE,
                [x - e, y - e, x + e, y + e],
                [-e, -e],
                [e, e],
                [r, a * strength, 0., 0., 0., 0.],
            );
        }
    }

    pub fn waits(&self) -> bool {
        self.due
    }
}

const VERTEX: &str = "#version 100
attribute vec2 p; attribute vec3 l; attribute vec2 a; attribute vec4 b;
uniform vec2 size; varying vec3 at; varying vec2 m; varying vec4 n;
void main() { at = l; m = a; n = b; gl_Position = vec4(p / size * 2.0 - 1.0, 0.0, 1.0); }";
/// Colours come and leave multiplied by their strength, and are mixed that way.
const FRAGMENT: &str = "#version 100
precision highp float;
varying vec3 at; varying vec2 m; varying vec4 n;
uniform vec4 low; uniform vec4 mid; uniform vec4 high; uniform vec3 ground; uniform vec2 span; uniform vec2 dark;
void main() {
    vec4 c; float s = 1.0;
    if (at.z < 0.5) {
        float u = at.y;
        float a = u < 0.55 ? mix(dark.x, dark.y, u / 0.55) : mix(dark.y, 0.0, (u - 0.55) / 0.45);
        c = vec4(ground, 1.0) * a * m.x;
    } else if (at.z < 1.5) {
        float x = m.x - abs(at.x), y = m.y - at.y, r = n.x;
        s = min(clamp(x + 0.5, 0.0, 1.0), clamp(y + 0.5, 0.0, 1.0));
        if (x < r && y < r) {
            vec2 q = vec2(x, y) / r;
            float d = q.x - q.y, f = d * d - 2.0 * (q.x + q.y) + 1.0;
            vec2 g = vec2(2.0 * d - 2.0, -2.0 * d - 2.0);
            s = min(s, clamp(0.5 - f * r / max(length(g), 0.001), 0.0, 1.0));
        }
        float u = at.y / span.x, half_way = 0.55 * span.y;
        c = u < half_way ? mix(low, mid, u / half_way) : mix(mid, high, clamp((u - half_way) / (0.45 * span.y), 0.0, 1.0));
    } else if (at.z < 2.5) {
        c = vec4(ground, 1.0) * m.y;
        s = clamp(m.x - length(at.xy) + 0.5, 0.0, 1.0);
    } else {
        float t = at.x, tall = floor((n.w + 0.5) / 4.0), layer = n.w - tall * 4.0;
        float y = m.x + t * (m.y + t * (n.x + t * n.y));
        float slope = (m.y + t * (2.0 * n.x + t * 3.0 * n.y)) / n.z;
        s = clamp((at.y - y) / sqrt(1.0 + slope * slope) + 0.5, 0.0, 1.0);
        c = layer < 0.5 ? low : layer < 1.5 ? mid : high;
        float u = at.y / tall;
        c *= u < 0.7 ? mix(1.0, 0.7, u / 0.7) : mix(0.7, 0.25, (u - 0.7) / 0.3);
    }
    gl_FragColor = c * s;
}";

/// Slint takes pictures whose colours are not multiplied by their strength.
const APART: &str = "#version 100
precision highp float;
uniform sampler2D from; uniform vec2 size;
void main() {
    vec4 c = texture2D(from, gl_FragCoord.xy / size);
    gl_FragColor = vec4(c.rgb / max(c.a, 0.001), c.a);
}";

/// Puts a program together from its two halves; `names` are the inputs in their order.
pub unsafe fn program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    names: &[&str],
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    for (kind, text) in [
        (glow::VERTEX_SHADER, vertex),
        (glow::FRAGMENT_SHADER, fragment),
    ] {
        let s = gl.create_shader(kind)?;
        gl.shader_source(s, text);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            return Err(gl.get_shader_info_log(s));
        }
        gl.attach_shader(program, s);
        gl.delete_shader(s);
    }
    for (i, n) in names.iter().enumerate() {
        gl.bind_attrib_location(program, i as u32, n);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    Ok(program)
}

/// A picture that can be drawn into.
struct Sheet {
    texture: glow::Texture,
    frame: glow::Framebuffer,
}

/// What the graphics card holds for it.
pub struct Stage {
    gl: std::rc::Rc<glow::Context>,
    program: glow::Program,
    at: [Option<glow::UniformLocation>; 7],
    apart: glow::Program,
    apart_size: Option<glow::UniformLocation>,
    corners: glow::Buffer,
    array: Option<glow::VertexArray>,
    /// Where it is put together, and what is shown.
    sheets: [Sheet; 2],
    pub size: (u32, u32),
}

impl Stage {
    pub unsafe fn new(gl: std::rc::Rc<glow::Context>) -> Result<Self, String> {
        let names = ["p", "l", "a", "b"];
        let own = program(&gl, VERTEX, FRAGMENT, &names)?;
        let at = ["size", "low", "mid", "high", "ground", "span", "dark"]
            .map(|n| gl.get_uniform_location(own, n));
        let apart = program(&gl, VERTEX, APART, &names)?;
        let sheet = || -> Result<Sheet, String> {
            Ok(Sheet {
                texture: gl.create_texture()?,
                frame: gl.create_framebuffer()?,
            })
        };
        let me = Self {
            program: own,
            at,
            apart_size: gl.get_uniform_location(apart, "size"),
            apart,
            corners: gl.create_buffer()?,
            array: gl.create_vertex_array().ok(),
            sheets: [sheet()?, sheet()?],
            size: (0, 0),
            gl,
        };
        if me.array.is_some() {
            me.gl.bind_vertex_array(me.array);
            me.inputs();
        }
        Ok(me)
    }

    pub fn out(&self) -> glow::Texture {
        self.sheets[1].texture
    }

    unsafe fn inputs(&self) {
        let gl = &self.gl;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.corners));
        let mut from = 0;
        for (i, n) in [2, 3, 2, 4].into_iter().enumerate() {
            gl.enable_vertex_attrib_array(i as u32);
            let stride = (FLOATS * 4) as i32;
            gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride, from * 4);
            from += n;
        }
    }

    unsafe fn resize(&mut self, size: (u32, u32)) {
        let gl = &self.gl;
        gl.active_texture(glow::TEXTURE0);
        for sheet in &self.sheets {
            gl.bind_texture(glow::TEXTURE_2D, Some(sheet.texture));
            crate::video::smooth(gl);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                size.0 as i32,
                size.1 as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(sheet.frame));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(sheet.texture),
                0,
            );
        }
        gl.bind_texture(glow::TEXTURE_2D, None);
        self.size = size;
    }

    /// Draws what is due; whether the picture has another size than before. Slint sets everything
    /// it needs anew before it draws, but for where it draws to.
    pub unsafe fn draw(&mut self, s: &mut Scene, window: slint::PhysicalSize) -> bool {
        s.due = false;
        let fresh = self.size != s.size;
        if fresh {
            self.resize(s.size);
        }
        let (w, h) = (s.size.0 as f32, s.size.1 as f32);
        // Behind everything else, for the second step: a box over all of it.
        let count = (s.corners.len() / FLOATS) as i32;
        s.quad(FLOOR, [0., 0., w, h], [0.; 2], [0.; 2], [0.; 6]);
        let gl = &self.gl;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.sheets[0].frame));
        gl.viewport(0, 0, s.size.0 as i32, s.size.1 as i32);
        for k in [glow::SCISSOR_TEST, glow::STENCIL_TEST, glow::CULL_FACE] {
            gl.disable(k);
        }
        gl.color_mask(true, true, true, true);
        gl.clear_color(0., 0., 0., 0.);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(self.program));
        let [size, low, mid, high, ground, span, dark] = &self.at;
        gl.uniform_2_f32(size.as_ref(), w, h);
        for (at, c) in [low, mid, high].into_iter().zip(s.inks) {
            gl.uniform_4_f32(at.as_ref(), c[0], c[1], c[2], c[3]);
        }
        gl.uniform_3_f32(ground.as_ref(), s.ground[0], s.ground[1], s.ground[2]);
        gl.uniform_2_f32(span.as_ref(), s.span.0, s.span.1);
        let (a, b) = if s.light { (0.26, 0.09) } else { (0.30, 0.11) };
        gl.uniform_2_f32(dark.as_ref(), a, b);
        match self.array {
            Some(_) => {
                gl.bind_vertex_array(self.array);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.corners));
            }
            None => self.inputs(),
        }
        let bytes =
            std::slice::from_raw_parts(s.corners.as_ptr().cast::<u8>(), s.corners.len() * 4);
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
        gl.draw_arrays(glow::TRIANGLES, 0, count);

        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.sheets[1].frame));
        gl.disable(glow::BLEND);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.sheets[0].texture));
        gl.use_program(Some(self.apart));
        gl.uniform_2_f32(self.apart_size.as_ref(), w, h);
        gl.draw_arrays(glow::TRIANGLES, count, 6);
        gl.bind_texture(glow::TEXTURE_2D, None);
        if self.array.is_none() {
            (2..4).for_each(|i| gl.disable_vertex_attrib_array(i));
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.viewport(0, 0, window.width as i32, window.height as i32);
        fresh
    }
}

impl Drop for Stage {
    /// Only while the window's context is the current one.
    fn drop(&mut self) {
        unsafe {
            let gl = &self.gl;
            gl.delete_program(self.program);
            gl.delete_program(self.apart);
            gl.delete_buffer(self.corners);
            if let Some(a) = self.array {
                gl.delete_vertex_array(a);
            }
            for sheet in &self.sheets {
                gl.delete_texture(sheet.texture);
                gl.delete_framebuffer(sheet.frame);
            }
        }
    }
}
