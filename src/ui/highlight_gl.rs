//! GPU selection highlight drawn via an `egui_glow` paint callback.
//!
//! Light pages: multiply blending (`dst * color`) — the page background takes
//! the highlight color while black text is mathematically unchanged. Dark
//! pages: regular alpha blending with a dark gray, standing out against the
//! darkened page background without covering the light text.

use std::sync::OnceLock;

/// Full-screen quad in NDC (triangle strip), drawn into the callback viewport
/// which egui_glow already set to the highlight rect.
const QUAD: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0];

fn quad_bytes() -> &'static [u8] {
    // SAFETY: [f32; 8] is plain data.
    unsafe {
        std::slice::from_raw_parts(QUAD.as_ptr().cast::<u8>(), std::mem::size_of::<[f32; 8]>())
    }
}

struct Pipeline {
    program: egui_glow::glow::Program,
    vao: Option<egui_glow::glow::VertexArray>,
    vbo: egui_glow::glow::Buffer,
    u_screen_size: egui_glow::glow::UniformLocation,
    u_color: egui_glow::glow::UniformLocation,
    a_pos: Option<u32>,
}

static PIPELINE: OnceLock<Pipeline> = OnceLock::new();

impl Pipeline {
    unsafe fn new(gl: &egui_glow::glow::Context) -> Self {
        use egui_glow::glow::HasContext as _;
        let shader_version = egui_glow::ShaderVersion::get(gl);
        let header = shader_version.version_declaration();
        let new_iface = shader_version.is_new_shader_interface();
        let vertex = format!(
            "{header}{} uniform vec2 u_screen_size;\nvoid main() {{ gl_Position = vec4(a_pos, 0.0, 1.0); }}",
            if new_iface {
                "in vec2 a_pos;"
            } else {
                "attribute vec2 a_pos;"
            }
        );
        let fragment = format!(
            "{header}uniform vec4 u_color;\n{} void main() {{ {} = u_color; }}",
            if new_iface {
                "out vec4 frag_color;"
            } else {
                ""
            },
            if new_iface {
                "frag_color"
            } else {
                "gl_FragColor"
            }
        );
        let program = unsafe {
            let vs = compile_shader(gl, egui_glow::glow::VERTEX_SHADER, &vertex);
            let fs = compile_shader(gl, egui_glow::glow::FRAGMENT_SHADER, &fragment);
            let program = gl.create_program().expect("create_program");
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                panic!(
                    "selection highlight link: {}",
                    gl.get_program_info_log(program)
                );
            }
            gl.detach_shader(program, vs);
            gl.detach_shader(program, fs);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            program
        };
        let u_screen_size = gl
            .get_uniform_location(program, "u_screen_size")
            .expect("u_screen_size uniform");
        let u_color = gl
            .get_uniform_location(program, "u_color")
            .expect("u_color uniform");
        let a_pos = gl.get_attrib_location(program, "a_pos");
        let vbo = gl.create_buffer().expect("create_buffer");
        unsafe {
            gl.bind_buffer(egui_glow::glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(
                egui_glow::glow::ARRAY_BUFFER,
                quad_bytes(),
                egui_glow::glow::STATIC_DRAW,
            );
        }
        let vao = if supports_vao(gl) {
            unsafe {
                let vao = gl.create_vertex_array().expect("create_vertex_array");
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(egui_glow::glow::ARRAY_BUFFER, Some(vbo));
                if let Some(loc) = a_pos {
                    gl.vertex_attrib_pointer_f32(loc, 2, egui_glow::glow::FLOAT, false, 0, 0);
                    gl.enable_vertex_attrib_array(loc);
                }
                gl.bind_vertex_array(None);
                Some(vao)
            }
        } else {
            None
        };
        unsafe {
            gl.bind_buffer(egui_glow::glow::ARRAY_BUFFER, None);
        }
        Self {
            program,
            vao,
            vbo,
            u_screen_size,
            u_color,
            a_pos,
        }
    }
}

unsafe fn compile_shader(
    gl: &egui_glow::glow::Context,
    kind: u32,
    src: &str,
) -> egui_glow::glow::Shader {
    use egui_glow::glow::HasContext as _;
    let shader = gl.create_shader(kind).expect("create_shader");
    gl.shader_source(shader, src);
    gl.compile_shader(shader);
    if !gl.get_shader_compile_status(shader) {
        panic!(
            "selection highlight shader: {}",
            gl.get_shader_info_log(shader)
        );
    }
    shader
}

fn supports_vao(gl: &egui_glow::glow::Context) -> bool {
    use egui_glow::glow::HasContext as _;
    let version = unsafe { gl.get_parameter_string(egui_glow::glow::VERSION) };
    let legacy = version.contains("OpenGL ES 2.0")
        || (version.starts_with('2') && !version.contains("OpenGL ES"));
    if legacy {
        let extensions = gl.supported_extensions();
        extensions.contains("vertex_array_object")
    } else {
        true
    }
}

/// Draw the highlight over `rect`. Called from the paint callback; the GL
/// viewport is already limited to the callback rect.
unsafe fn draw(gl: &egui_glow::glow::Context, viewport_size: [f32; 2], dark_pages: bool) {
    use egui_glow::glow::HasContext as _;
    let pipeline = PIPELINE.get_or_init(|| unsafe { Pipeline::new(gl) });
    gl.use_program(Some(pipeline.program));
    gl.uniform_2_f32(
        Some(&pipeline.u_screen_size),
        viewport_size[0],
        viewport_size[1],
    );
    if dark_pages {
        // Alpha-blended dark gray (premultiplied for egui's ONE /
        // ONE_MINUS_SRC_ALPHA blending).
        let (r, g, b) = (85.0 / 255.0, 90.0 / 255.0, 100.0 / 255.0);
        let a = 0.45_f32;
        gl.uniform_4_f32(Some(&pipeline.u_color), r * a, g * a, b * a, a);
        gl.blend_func(egui_glow::glow::ONE, egui_glow::glow::ONE_MINUS_SRC_ALPHA);
    } else {
        // Multiply blend: background * highlight color, text unchanged.
        gl.uniform_4_f32(
            Some(&pipeline.u_color),
            168.0 / 255.0,
            203.0 / 255.0,
            1.0,
            1.0,
        );
        gl.blend_func(egui_glow::glow::DST_COLOR, egui_glow::glow::ZERO);
    }
    if let Some(vao) = pipeline.vao {
        gl.bind_vertex_array(Some(vao));
    } else {
        gl.bind_buffer(egui_glow::glow::ARRAY_BUFFER, Some(pipeline.vbo));
        if let Some(loc) = pipeline.a_pos {
            gl.vertex_attrib_pointer_f32(loc, 2, egui_glow::glow::FLOAT, false, 0, 0);
            gl.enable_vertex_attrib_array(loc);
        }
    }
    gl.draw_arrays(egui_glow::glow::TRIANGLE_STRIP, 0, 4);
}

/// Queue a GPU-drawn selection highlight for `rect`.
pub fn draw_highlight(ui: &egui::Ui, rect: egui::Rect, dark_pages: bool) {
    let callback = egui::PaintCallback {
        rect,
        callback: std::sync::Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
            let vp = info.viewport_in_pixels();
            unsafe {
                draw(
                    painter.gl(),
                    [vp.width_px as f32, vp.height_px as f32],
                    dark_pages,
                );
            }
        })),
    };
    ui.painter().add(callback);
}
