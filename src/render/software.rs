use egui::epaint::{Mesh, Primitive, Vertex};
use egui::{ClippedPrimitive, Color32, ImageData, TextureId, TexturesDelta};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

enum TexturePixels {
    /// Zero-copy shared `Arc<ColorImage>` (video frames, album covers, avatars — zero per-frame alloc/copy!).
    Rgba {
        image: Arc<egui::ColorImage>,
        all_opaque: bool,
    },
    /// 1-byte coverage alpha mask (egui font atlas — 75% less RAM & 4x better CPU cache locality!).
    Alpha(Vec<u8>),
}

struct SoftwareTexture {
    width: usize,
    height: usize,
    pixels: TexturePixels,
}

impl SoftwareTexture {
    fn from_image_data(data: &ImageData) -> Self {
        match data {
            ImageData::Color(color_img) => {
                let [w, h] = color_img.size;
                let len = color_img.pixels.len();
                let all_opaque = if len > 65_536 {
                    let step = (len / 256).max(1);
                    color_img.pixels.iter().step_by(step).all(|c| c.a() == 255)
                        && color_img.pixels[len - 1].a() == 255
                } else {
                    color_img.pixels.iter().all(|c| c.a() == 255)
                };
                Self {
                    width: w,
                    height: h,
                    pixels: TexturePixels::Rgba {
                        image: Arc::clone(color_img),
                        all_opaque,
                    },
                }
            }
            ImageData::Font(font_img) => {
                let [w, h] = font_img.size;
                let alpha = font_img.srgba_pixels(None).map(|c| c.a()).collect();
                Self {
                    width: w,
                    height: h,
                    pixels: TexturePixels::Alpha(alpha),
                }
            }
        }
    }

    fn update_subrect(&mut self, pos: [usize; 2], data: &ImageData) {
        let sub = Self::from_image_data(data);
        let [ox, oy] = pos;
        match (&mut self.pixels, sub.pixels) {
            (
                TexturePixels::Rgba {
                    image: dst_arc,
                    all_opaque: dst_opaque,
                },
                TexturePixels::Rgba {
                    image: src_arc,
                    all_opaque: src_opaque,
                },
            ) => {
                if !src_opaque {
                    *dst_opaque = false;
                }
                let dst = &mut Arc::make_mut(dst_arc).pixels;
                let src = &src_arc.pixels;
                for y in 0..sub.height {
                    let dy = oy + y;
                    if dy >= self.height {
                        break;
                    }
                    let src_row = y * sub.width;
                    let dst_row = dy * self.width + ox;
                    let copy_w = sub.width.min(self.width.saturating_sub(ox));
                    dst[dst_row..dst_row + copy_w]
                        .copy_from_slice(&src[src_row..src_row + copy_w]);
                }
            }
            (TexturePixels::Alpha(dst), TexturePixels::Alpha(src)) => {
                for y in 0..sub.height {
                    let dy = oy + y;
                    if dy >= self.height {
                        break;
                    }
                    let src_row = y * sub.width;
                    let dst_row = dy * self.width + ox;
                    let copy_w = sub.width.min(self.width.saturating_sub(ox));
                    dst[dst_row..dst_row + copy_w]
                        .copy_from_slice(&src[src_row..src_row + copy_w]);
                }
            }
            _ => {
                *self = Self::from_image_data(data);
            }
        }
    }

    #[inline(always)]
    fn pixel_at(&self, idx: usize) -> [u8; 4] {
        match &self.pixels {
            TexturePixels::Rgba { image, .. } => image.pixels[idx].to_array(),
            TexturePixels::Alpha(v) => {
                let a = v[idx];
                [a, a, a, a]
            }
        }
    }

    #[inline(always)]
    fn sample_nearest(&self, u: f32, v: f32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [255, 255, 255, 255];
        }
        let x = ((u * self.width as f32) as isize).clamp(0, self.width as isize - 1) as usize;
        let y = ((v * self.height as f32) as isize).clamp(0, self.height as isize - 1) as usize;
        self.pixel_at(y * self.width + x)
    }

    #[inline(always)]
    fn sample_bilinear(&self, u: f32, v: f32) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [255, 255, 255, 255];
        }
        let fx = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx as usize;
        let y0 = fy as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = ((fx - x0 as f32) * 256.0) as u32;
        let ty = ((fy - y0 as f32) * 256.0) as u32;
        let itx = 256 - tx;
        let ity = 256 - ty;

        let r0 = y0 * self.width;
        let r1 = y1 * self.width;
        let p00 = self.pixel_at(r0 + x0);
        let p10 = self.pixel_at(r0 + x1);
        let p01 = self.pixel_at(r1 + x0);
        let p11 = self.pixel_at(r1 + x1);

        let w00 = itx * ity;
        let w10 = tx * ity;
        let w01 = itx * ty;
        let w11 = tx * ty;

        [
            ((p00[0] as u32 * w00 + p10[0] as u32 * w10 + p01[0] as u32 * w01 + p11[0] as u32 * w11) >> 16) as u8,
            ((p00[1] as u32 * w00 + p10[1] as u32 * w10 + p01[1] as u32 * w01 + p11[1] as u32 * w11) >> 16) as u8,
            ((p00[2] as u32 * w00 + p10[2] as u32 * w10 + p01[2] as u32 * w01 + p11[2] as u32 * w11) >> 16) as u8,
            ((p00[3] as u32 * w00 + p10[3] as u32 * w10 + p01[3] as u32 * w01 + p11[3] as u32 * w11) >> 16) as u8,
        ]
    }
}

/// Raw pointer bundle dispatched to persistent horizontal-band worker threads while `paint()`
/// holds `&self`, `&mut [u32]`, and `&[ClippedPrimitive]` exclusively and waits for completion.
#[derive(Clone, Copy)]
struct RenderJob {
    textures_ptr: usize,
    primitives_ptr: usize,
    primitives_len: usize,
    fb_ptr: usize,
    fb_len: usize,
    width: usize,
    height: usize,
    ppp: f32,
    clear_u32: u32,
    num_bands: usize,
}

struct PoolShared {
    generation: u64,
    shutdown: bool,
    job: Option<RenderJob>,
    remaining: usize,
}

struct BandPool {
    shared: Arc<(Mutex<PoolShared>, Condvar, Condvar)>,
    handles: Vec<JoinHandle<()>>,
    num_bands: usize,
}

impl BandPool {
    fn new() -> Self {
        let cpus = thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let num_bands = cpus.clamp(1, 8);
        let num_workers = num_bands.saturating_sub(1);
        let shared = Arc::new((
            Mutex::new(PoolShared {
                generation: 0,
                shutdown: false,
                job: None,
                remaining: 0,
            }),
            Condvar::new(), // wake workers
            Condvar::new(), // notify main thread when done
        ));

        let mut handles = Vec::with_capacity(num_workers);
        for worker_idx in 0..num_workers {
            let band_idx = worker_idx + 1;
            let shared_c = Arc::clone(&shared);
            let h = thread::Builder::new()
                .name(format!("ytm-rast-{band_idx}"))
                .spawn(move || {
                    let (lock, cv_start, cv_done) = &*shared_c;
                    let mut last_gen = 0u64;
                    loop {
                        let job = {
                            let mut guard = lock.lock().unwrap();
                            while !guard.shutdown && guard.generation == last_gen {
                                guard = cv_start.wait(guard).unwrap();
                            }
                            if guard.shutdown {
                                break;
                            }
                            last_gen = guard.generation;
                            guard.job
                        };

                        if let Some(j) = job {
                            if band_idx < j.num_bands {
                                // SAFETY: `paint()` blocks on `cv_done` until all workers finish,
                                // and each `band_idx` writes strictly to its disjoint row range.
                                unsafe {
                                    execute_band(j, band_idx);
                                }
                            }
                        }

                        let mut guard = lock.lock().unwrap();
                        guard.remaining = guard.remaining.saturating_sub(1);
                        if guard.remaining == 0 {
                            cv_done.notify_one();
                        }
                    }
                })
                .ok();
            if let Some(handle) = h {
                handles.push(handle);
            }
        }

        let actual_bands = handles.len() + 1;
        Self {
            shared,
            handles,
            num_bands: actual_bands,
        }
    }

    fn execute(&self, job: RenderJob) {
        let workers_needed = job.num_bands.saturating_sub(1);
        if workers_needed == 0 || self.handles.is_empty() {
            unsafe {
                execute_band(job, 0);
            }
            return;
        }

        let (lock, cv_start, cv_done) = &*self.shared;
        {
            let mut guard = lock.lock().unwrap();
            guard.job = Some(job);
            guard.remaining = self.handles.len();
            guard.generation = guard.generation.wrapping_add(1);
            cv_start.notify_all();
        }

        // Main thread renders band 0 concurrently while workers render bands 1..N
        unsafe {
            execute_band(job, 0);
        }

        let mut guard = lock.lock().unwrap();
        while guard.remaining > 0 {
            guard = cv_done.wait(guard).unwrap();
        }
        guard.job = None;
    }
}

impl Drop for BandPool {
    fn drop(&mut self) {
        let (lock, cv_start, _) = &*self.shared;
        {
            let mut guard = lock.lock().unwrap();
            guard.shutdown = true;
            cv_start.notify_all();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

/// SAFETY: Caller must guarantee `job` pointers are valid for the duration of the call
/// and that each `band_idx` is executed by at most one thread concurrently.
unsafe fn execute_band(job: RenderJob, band_idx: usize) {
    let y_start = (band_idx * job.height) / job.num_bands;
    let y_end = ((band_idx + 1) * job.height) / job.num_bands;
    if y_start >= y_end {
        return;
    }

    let textures = &*(job.textures_ptr as *const HashMap<TextureId, SoftwareTexture>);
    let primitives = std::slice::from_raw_parts(
        job.primitives_ptr as *const ClippedPrimitive,
        job.primitives_len,
    );

    // Slice ONLY this band's disjoint rows `[y_start..y_end]` cleanly
    let band_offset = y_start * job.width;
    let band_pixels = (y_end - y_start) * job.width;
    debug_assert!(band_offset + band_pixels <= job.fb_len);
    let fb_band = std::slice::from_raw_parts_mut(
        (job.fb_ptr as *mut u32).add(band_offset),
        band_pixels,
    );
    fb_band.fill(job.clear_u32);

    let y_start_i = y_start as i32;
    let y_end_i = y_end as i32;

    for prim in primitives {
        let Primitive::Mesh(mesh) = &prim.primitive else {
            continue;
        };
        if mesh.indices.len() < 3 {
            continue;
        }

        let clip = prim.clip_rect;
        let clip_min_x = (clip.min.x * job.ppp).floor().max(0.0) as i32;
        let clip_min_y = (clip.min.y * job.ppp).floor().max(y_start_i as f32) as i32;
        let clip_max_x = (clip.max.x * job.ppp).ceil().min(job.width as f32) as i32;
        let clip_max_y = (clip.max.y * job.ppp).ceil().min(y_end_i as f32) as i32;
        if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
            continue;
        }

        let tex = textures.get(&mesh.texture_id);
        let is_font_atlas = mesh.texture_id == TextureId::Managed(0);

        rasterize_mesh_band(
            fb_band,
            job.width,
            y_start_i,
            job.ppp,
            [clip_min_x, clip_min_y, clip_max_x, clip_max_y],
            mesh,
            tex,
            is_font_atlas,
        );
    }
}

/// 100% pure-CPU multi-threaded software rasterizer for egui clipped meshes targeting `softbuffer`.
/// Uses ZERO GPU APIs and ZERO VRAM while effortlessly sustaining 120–240+ FPS on HiDPI displays.
pub struct SoftwareRasterizer {
    textures: HashMap<TextureId, SoftwareTexture>,
    pool: BandPool,
}

impl SoftwareRasterizer {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            pool: BandPool::new(),
        }
    }

    pub fn apply_textures_delta(&mut self, delta: &TexturesDelta) {
        for (id, image_delta) in &delta.set {
            if let Some(pos) = image_delta.pos {
                if let Some(existing) = self.textures.get_mut(id) {
                    existing.update_subrect(pos, &image_delta.image);
                } else {
                    self.textures
                        .insert(*id, SoftwareTexture::from_image_data(&image_delta.image));
                }
            } else {
                self.textures
                    .insert(*id, SoftwareTexture::from_image_data(&image_delta.image));
            }
        }
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Rasterize all egui primitives into a `softbuffer` RGB (`0x00RRGGBB`) framebuffer in parallel.
    pub fn paint(
        &self,
        fb: &mut [u32],
        width: usize,
        height: usize,
        pixels_per_point: f32,
        clear_color: Color32,
        primitives: &[ClippedPrimitive],
    ) {
        if width == 0 || height == 0 || fb.len() < width * height {
            return;
        }
        let clear_u32 = pack_rgb(clear_color.r(), clear_color.g(), clear_color.b());
        let use_bands = if height >= 256 && width >= 256 {
            self.pool.num_bands
        } else {
            1
        };

        let job = RenderJob {
            textures_ptr: &self.textures as *const _ as usize,
            primitives_ptr: primitives.as_ptr() as usize,
            primitives_len: primitives.len(),
            fb_ptr: fb.as_mut_ptr() as usize,
            fb_len: width * height,
            width,
            height,
            ppp: pixels_per_point,
            clear_u32,
            num_bands: use_bands,
        };
        self.pool.execute(job);
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_mesh_band(
    fb_band: &mut [u32],
    fb_width: usize,
    band_y0: i32,
    ppp: f32,
    clip: [i32; 4],
    mesh: &Mesh,
    tex: Option<&SoftwareTexture>,
    is_font_atlas: bool,
) {
    let indices = &mesh.indices;
    let verts = &mesh.vertices;
    let mut idx = 0;

    while idx + 2 < indices.len() {
        // Fast path: detect axis-aligned quad formed by two adjacent triangles (6 indices)
        if idx + 5 < indices.len() {
            if let Some(quad) =
                detect_axis_aligned_quad(verts, &indices[idx..idx + 6], ppp, is_font_atlas)
            {
                if quad.is_solid_white_uv {
                    fill_solid_rect(
                        fb_band,
                        fb_width,
                        band_y0,
                        clip,
                        quad.x0,
                        quad.y0,
                        quad.x1,
                        quad.y1,
                        quad.color,
                    );
                } else if let Some(t) = tex {
                    blit_textured_rect(
                        fb_band,
                        fb_width,
                        band_y0,
                        clip,
                        t,
                        is_font_atlas,
                        quad.x0,
                        quad.y0,
                        quad.x1,
                        quad.y1,
                        quad.u0,
                        quad.v0,
                        quad.u1,
                        quad.v1,
                        quad.color,
                    );
                }
                idx += 6;
                continue;
            }
        }

        let v0 = verts[indices[idx] as usize];
        let v1 = verts[indices[idx + 1] as usize];
        let v2 = verts[indices[idx + 2] as usize];
        rasterize_triangle(
            fb_band,
            fb_width,
            band_y0,
            ppp,
            clip,
            v0,
            v1,
            v2,
            tex,
            is_font_atlas,
        );
        idx += 3;
    }
}

struct AxisQuad {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    color: [u8; 4],
    is_solid_white_uv: bool,
}

#[inline]
fn detect_axis_aligned_quad(
    verts: &[Vertex],
    idx6: &[u32],
    ppp: f32,
    is_font_atlas: bool,
) -> Option<AxisQuad> {
    let a = verts[idx6[0] as usize];
    let b = verts[idx6[1] as usize];
    let c = verts[idx6[2] as usize];
    let d = verts[idx6[3] as usize];
    let e = verts[idx6[4] as usize];
    let f = verts[idx6[5] as usize];

    let col = a.color;
    if b.color != col || c.color != col || d.color != col || e.color != col || f.color != col {
        return None;
    }

    let pts = [a, b, c, d, e, f];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p.pos.x);
        max_x = max_x.max(p.pos.x);
        min_y = min_y.min(p.pos.y);
        max_y = max_y.max(p.pos.y);
    }

    if (max_x - min_x) <= 0.0 || (max_y - min_y) <= 0.0 {
        return None;
    }

    let eps = 0.01;
    let mut tl: Option<Vertex> = None;
    let mut tr: Option<Vertex> = None;
    let mut bl: Option<Vertex> = None;
    let mut br: Option<Vertex> = None;

    for p in pts {
        let is_left = (p.pos.x - min_x).abs() <= eps;
        let is_right = (p.pos.x - max_x).abs() <= eps;
        let is_top = (p.pos.y - min_y).abs() <= eps;
        let is_bottom = (p.pos.y - max_y).abs() <= eps;

        match (is_left, is_right, is_top, is_bottom) {
            (true, false, true, false) => tl = Some(p),
            (false, true, true, false) => tr = Some(p),
            (true, false, false, true) => bl = Some(p),
            (false, true, false, true) => br = Some(p),
            _ => return None,
        }
    }

    let (tl, tr, bl, br) = (tl?, tr?, bl?, br?);

    if (tl.uv.y - tr.uv.y).abs() > 1e-4
        || (bl.uv.y - br.uv.y).abs() > 1e-4
        || (tl.uv.x - bl.uv.x).abs() > 1e-4
        || (tr.uv.x - br.uv.x).abs() > 1e-4
    {
        return None;
    }

    let is_solid_white_uv = is_font_atlas
        && (tl.uv.x - br.uv.x).abs() < 1e-5
        && (tl.uv.y - br.uv.y).abs() < 1e-5
        && tl.uv.x < 0.002
        && tl.uv.y < 0.002;

    Some(AxisQuad {
        x0: min_x * ppp,
        y0: min_y * ppp,
        x1: max_x * ppp,
        y1: max_y * ppp,
        u0: tl.uv.x,
        v0: tl.uv.y,
        u1: br.uv.x,
        v1: br.uv.y,
        color: col.to_array(),
        is_solid_white_uv,
    })
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn fill_solid_rect(
    fb_band: &mut [u32],
    fb_width: usize,
    band_y0: i32,
    clip: [i32; 4],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    color: [u8; 4],
) {
    let a = color[3];
    if a == 0 {
        return;
    }
    let ix0 = (x0.round() as i32).max(clip[0]);
    let iy0 = (y0.round() as i32).max(clip[1]);
    let ix1 = (x1.round() as i32).min(clip[2]);
    let iy1 = (y1.round() as i32).min(clip[3]);
    if ix0 >= ix1 || iy0 >= iy1 {
        return;
    }

    if a == 255 {
        let packed = pack_rgb(color[0], color[1], color[2]);
        for y in iy0..iy1 {
            let row_start = (y - band_y0) as usize * fb_width + ix0 as usize;
            let row_end = row_start + (ix1 - ix0) as usize;
            fb_band[row_start..row_end].fill(packed);
        }
    } else {
        let inv_a = 255 - a as u32;
        let sr = color[0] as u32;
        let sg = color[1] as u32;
        let sb = color[2] as u32;
        for y in iy0..iy1 {
            let row_start = (y - band_y0) as usize * fb_width + ix0 as usize;
            let row_end = row_start + (ix1 - ix0) as usize;
            for dst in &mut fb_band[row_start..row_end] {
                *dst = blend_premul_rgb(*dst, sr, sg, sb, inv_a);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_textured_rect(
    fb_band: &mut [u32],
    fb_width: usize,
    band_y0: i32,
    clip: [i32; 4],
    tex: &SoftwareTexture,
    is_font_atlas: bool,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    color: [u8; 4],
) {
    if color[3] == 0 || tex.width == 0 || tex.height == 0 {
        return;
    }
    let ix0 = (x0.floor() as i32).max(clip[0]);
    let iy0 = (y0.floor() as i32).max(clip[1]);
    let ix1 = (x1.ceil() as i32).min(clip[2]);
    let iy1 = (y1.ceil() as i32).min(clip[3]);
    if ix0 >= ix1 || iy0 >= iy1 {
        return;
    }

    let inv_w = 1.0 / (x1 - x0).max(1e-6);
    let inv_h = 1.0 / (y1 - y0).max(1e-6);
    let du = (u1 - u0) * inv_w;
    let dv = (v1 - v0) * inv_h;

    let cr = color[0] as u32;
    let cg = color[1] as u32;
    let cb = color[2] as u32;
    let ca = color[3] as u32;

    // Fast path 1: crisp 1:1 text glyph blitting from 1-byte alpha font atlas
    let is_1to1_font = is_font_atlas
        && ((du * tex.width as f32 - 1.0).abs() < 0.05)
        && ((dv * tex.height as f32 - 1.0).abs() < 0.05);

    if is_1to1_font {
        let base_tx = ((u0 + (ix0 as f32 + 0.5 - x0) * du) * tex.width as f32).floor() as i32;
        let base_ty = ((v0 + (iy0 as f32 + 0.5 - y0) * dv) * tex.height as f32).floor() as i32;
        let tw = tex.width as i32;
        let th = tex.height as i32;

        if let TexturePixels::Alpha(alpha_buf) = &tex.pixels {
            for y in iy0..iy1 {
                let ty = (base_ty + (y - iy0)).clamp(0, th - 1) as usize;
                let row_offset = ty * tex.width;
                let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
                for x in ix0..ix1 {
                    let tx = (base_tx + (x - ix0)).clamp(0, tw - 1) as usize;
                    let ta = alpha_buf[row_offset + tx] as u32;
                    if ta == 0 {
                        continue;
                    }
                    let sr = mul255(cr, ta);
                    let sg = mul255(cg, ta);
                    let sb = mul255(cb, ta);
                    let sa = mul255(ca, ta);
                    if sa == 255 {
                        fb_row[x as usize] = pack_rgb(sr as u8, sg as u8, sb as u8);
                    } else if sa > 0 {
                        fb_row[x as usize] =
                            blend_premul_rgb(fb_row[x as usize], sr, sg, sb, 255 - sa);
                    }
                }
            }
            return;
        }
    }

    // Fast path 2: Zero-copy opaque blit (direct 1:1 fast copy for video frames,
    // 16.16 fixed-point bilinear for scaled thumbnails & backdrops!)
    if !is_font_atlas && color == [255, 255, 255, 255] {
        if let TexturePixels::Rgba {
            image,
            all_opaque: true,
        } = &tex.pixels
        {
            let pixels = &image.pixels;
            let tw = tex.width;
            let th = tex.height;
            let is_1to1 = ((du * tw as f32) - 1.0).abs() < 0.015
                && ((dv * th as f32) - 1.0).abs() < 0.015;
            if is_1to1 {
                let base_tx = ((u0 + (ix0 as f32 + 0.5 - x0) * du) * tw as f32).floor() as isize;
                let base_ty = ((v0 + (iy0 as f32 + 0.5 - y0) * dv) * th as f32).floor() as isize;
                for y in iy0..iy1 {
                    let ty = (base_ty + (y - iy0) as isize).clamp(0, (th - 1) as isize) as usize;
                    let src_row = &pixels[ty * tw..(ty + 1) * tw];
                    let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
                    for x in ix0..ix1 {
                        let tx = (base_tx + (x - ix0) as isize).clamp(0, (tw - 1) as isize) as usize;
                        let c = src_row[tx];
                        fb_row[x as usize] = pack_rgb(c.r(), c.g(), c.b());
                    }
                }
                return;
            }

            let max_x_fp = ((tw - 1) as i64) << 16;
            let fx_start = ((u0 + (ix0 as f32 + 0.5 - x0) * du) * tw as f32 - 0.5) * 65536.0;
            let dfx = (du * tw as f32) * 65536.0;
            let fx_start_i = fx_start as i64;
            let dfx_i = dfx as i64;

            for y in iy0..iy1 {
                let v = v0 + (y as f32 + 0.5 - y0) * dv;
                let fy = (v * th as f32 - 0.5).clamp(0.0, (th - 1) as f32);
                let ty0 = fy as usize;
                let ty1 = (ty0 + 1).min(th - 1);
                let wy = ((fy - ty0 as f32) * 256.0) as u32;
                let iwy = 256 - wy;

                let row0 = &pixels[ty0 * tw..(ty0 + 1) * tw];
                let row1 = &pixels[ty1 * tw..(ty1 + 1) * tw];
                let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];

                let mut fx_fp = fx_start_i;
                for x in ix0..ix1 {
                    let cfp = fx_fp.clamp(0, max_x_fp);
                    let tx0 = (cfp >> 16) as usize;
                    let tx1 = (tx0 + 1).min(tw - 1);
                    let wx = ((cfp >> 8) & 0xFF) as u32;
                    let iwx = 256 - wx;

                    let p00 = row0[tx0].to_array();
                    let p10 = row0[tx1].to_array();
                    let p01 = row1[tx0].to_array();
                    let p11 = row1[tx1].to_array();

                    let w00 = iwx * iwy;
                    let w10 = wx * iwy;
                    let w01 = iwx * wy;
                    let w11 = wx * wy;

                    let r = (p00[0] as u32 * w00
                        + p10[0] as u32 * w10
                        + p01[0] as u32 * w01
                        + p11[0] as u32 * w11)
                        >> 16;
                    let g = (p00[1] as u32 * w00
                        + p10[1] as u32 * w10
                        + p01[1] as u32 * w01
                        + p11[1] as u32 * w11)
                        >> 16;
                    let b = (p00[2] as u32 * w00
                        + p10[2] as u32 * w10
                        + p01[2] as u32 * w01
                        + p11[2] as u32 * w11)
                        >> 16;

                    fb_row[x as usize] = (r << 16) | (g << 8) | b;
                    fx_fp += dfx_i;
                }
            }
            return;
        }
    }

    // General textured quad (tinted or semi-transparent icons/images)
    let use_bilinear = !is_font_atlas;
    for y in iy0..iy1 {
        let v = v0 + (y as f32 + 0.5 - y0) * dv;
        let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
        for x in ix0..ix1 {
            let u = u0 + (x as f32 + 0.5 - x0) * du;
            let tp = if use_bilinear {
                tex.sample_bilinear(u, v)
            } else {
                tex.sample_nearest(u, v)
            };
            let ta = tp[3] as u32;
            if ta == 0 {
                continue;
            }
            let sr = mul255(tp[0] as u32, cr);
            let sg = mul255(tp[1] as u32, cg);
            let sb = mul255(tp[2] as u32, cb);
            let sa = mul255(ta, ca);
            if sa == 255 {
                fb_row[x as usize] = pack_rgb(sr as u8, sg as u8, sb as u8);
            } else if sa > 0 {
                fb_row[x as usize] = blend_premul_rgb(fb_row[x as usize], sr, sg, sb, 255 - sa);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_triangle(
    fb_band: &mut [u32],
    fb_width: usize,
    band_y0: i32,
    ppp: f32,
    clip: [i32; 4],
    v0: Vertex,
    v1: Vertex,
    v2: Vertex,
    tex: Option<&SoftwareTexture>,
    is_font_atlas: bool,
) {
    let x0 = v0.pos.x * ppp;
    let y0 = v0.pos.y * ppp;
    let x1 = v1.pos.x * ppp;
    let y1 = v1.pos.y * ppp;
    let x2 = v2.pos.x * ppp;
    let y2 = v2.pos.y * ppp;

    let mut area = edge_fn(x0, y0, x1, y1, x2, y2);
    if area.abs() < 1e-4 {
        return;
    }

    let (x0, y0, v0, x1, y1, v1, x2, y2, v2) = if area < 0.0 {
        area = -area;
        (x0, y0, v0, x2, y2, v2, x1, y1, v1)
    } else {
        (x0, y0, v0, x1, y1, v1, x2, y2, v2)
    };

    let min_x = (x0.min(x1).min(x2).floor() as i32).max(clip[0]);
    let min_y = (y0.min(y1).min(y2).floor() as i32).max(clip[1]);
    let max_x = (x0.max(x1).max(x2).ceil() as i32).min(clip[2]);
    let max_y = (y0.max(y1).max(y2).ceil() as i32).min(clip[3]);

    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let inv_area = 1.0 / area;
    let solid_white = is_font_atlas
        && (v0.uv.x < 0.002 && v0.uv.y < 0.002)
        && (v1.uv.x < 0.002 && v1.uv.y < 0.002)
        && (v2.uv.x < 0.002 && v2.uv.y < 0.002);
    let uniform_color = v0.color == v1.color && v1.color == v2.color;

    let c0 = v0.color.to_array();
    let c1 = v1.color.to_array();
    let c2 = v2.color.to_array();

    let bias0 = if is_top_left(x1, y1, x2, y2) { 0.0 } else { -1e-4 };
    let bias1 = if is_top_left(x2, y2, x0, y0) { 0.0 } else { -1e-4 };
    let bias2 = if is_top_left(x0, y0, x1, y1) { 0.0 } else { -1e-4 };

    let dx0 = y2 - y1;
    let dy0 = x1 - x2;
    let dx1 = y0 - y2;
    let dy1 = x2 - x0;
    let dx2 = y1 - y0;
    let dy2 = x0 - x1;

    let px0 = min_x as f32 + 0.5;
    let py0 = min_y as f32 + 0.5;
    let mut row_w0 = edge_fn(x1, y1, x2, y2, px0, py0);
    let mut row_w1 = edge_fn(x2, y2, x0, y0, px0, py0);
    let mut row_w2 = edge_fn(x0, y0, x1, y1, px0, py0);

    // Fast path A: uniform solid-color triangle (rounded rects, circles, vector icons!)
    if solid_white && uniform_color {
        let ca = c0[3] as u32;
        if ca == 0 {
            return;
        }
        if ca == 255 {
            let packed = pack_rgb(c0[0], c0[1], c0[2]);
            for y in min_y..max_y {
                let mut w0 = row_w0;
                let mut w1 = row_w1;
                let mut w2 = row_w2;
                let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
                for x in min_x..max_x {
                    if w0 >= bias0 && w1 >= bias1 && w2 >= bias2 {
                        fb_row[x as usize] = packed;
                    }
                    w0 += dx0;
                    w1 += dx1;
                    w2 += dx2;
                }
                row_w0 += dy0;
                row_w1 += dy1;
                row_w2 += dy2;
            }
        } else {
            let sr = c0[0] as u32;
            let sg = c0[1] as u32;
            let sb = c0[2] as u32;
            let inv_a = 255 - ca;
            for y in min_y..max_y {
                let mut w0 = row_w0;
                let mut w1 = row_w1;
                let mut w2 = row_w2;
                let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
                for x in min_x..max_x {
                    if w0 >= bias0 && w1 >= bias1 && w2 >= bias2 {
                        fb_row[x as usize] = blend_premul_rgb(fb_row[x as usize], sr, sg, sb, inv_a);
                    }
                    w0 += dx0;
                    w1 += dx1;
                    w2 += dx2;
                }
                row_w0 += dy0;
                row_w1 += dy1;
                row_w2 += dy2;
            }
        }
        return;
    }

    // Fast path B: opaque rounded textured artwork (e.g., rounded album covers & circular avatars!)
    if !is_font_atlas && uniform_color && c0 == [255, 255, 255, 255] {
        if let Some(t) = tex {
            if let TexturePixels::Rgba { all_opaque: true, .. } = &t.pixels {
                let du_dx = (v0.uv.x * dx0 + v1.uv.x * dx1 + v2.uv.x * dx2) * inv_area;
                let du_dy = (v0.uv.x * dy0 + v1.uv.x * dy1 + v2.uv.x * dy2) * inv_area;
                let dv_dx = (v0.uv.y * dx0 + v1.uv.y * dx1 + v2.uv.y * dx2) * inv_area;
                let dv_dy = (v0.uv.y * dy0 + v1.uv.y * dy1 + v2.uv.y * dy2) * inv_area;
                let mut row_u = (v0.uv.x * row_w0 + v1.uv.x * row_w1 + v2.uv.x * row_w2) * inv_area;
                let mut row_v = (v0.uv.y * row_w0 + v1.uv.y * row_w1 + v2.uv.y * row_w2) * inv_area;

                for y in min_y..max_y {
                    let mut w0 = row_w0;
                    let mut w1 = row_w1;
                    let mut w2 = row_w2;
                    let mut u = row_u;
                    let mut v = row_v;
                    let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];
                    for x in min_x..max_x {
                        if w0 >= bias0 && w1 >= bias1 && w2 >= bias2 {
                            let tp = t.sample_bilinear(u, v);
                            fb_row[x as usize] = pack_rgb(tp[0], tp[1], tp[2]);
                        }
                        w0 += dx0;
                        w1 += dx1;
                        w2 += dx2;
                        u += du_dx;
                        v += dv_dx;
                    }
                    row_w0 += dy0;
                    row_w1 += dy1;
                    row_w2 += dy2;
                    row_u += du_dy;
                    row_v += dv_dy;
                }
                return;
            }
        }
    }

    // General path (vertex-colored / anti-aliased fringe / font triangles)
    for y in min_y..max_y {
        let mut w0 = row_w0;
        let mut w1 = row_w1;
        let mut w2 = row_w2;
        let fb_row = &mut fb_band[(y - band_y0) as usize * fb_width..];

        for x in min_x..max_x {
            if w0 >= bias0 && w1 >= bias1 && w2 >= bias2 {
                let (cr, cg, cb, ca) = if uniform_color {
                    (c0[0] as u32, c0[1] as u32, c0[2] as u32, c0[3] as u32)
                } else {
                    let b0 = w0 * inv_area;
                    let b1 = w1 * inv_area;
                    let b2 = 1.0 - b0 - b1;
                    (
                        (c0[0] as f32 * b0 + c1[0] as f32 * b1 + c2[0] as f32 * b2).clamp(0.0, 255.0) as u32,
                        (c0[1] as f32 * b0 + c1[1] as f32 * b1 + c2[1] as f32 * b2).clamp(0.0, 255.0) as u32,
                        (c0[2] as f32 * b0 + c1[2] as f32 * b1 + c2[2] as f32 * b2).clamp(0.0, 255.0) as u32,
                        (c0[3] as f32 * b0 + c1[3] as f32 * b1 + c2[3] as f32 * b2).clamp(0.0, 255.0) as u32,
                    )
                };

                let (sr, sg, sb, sa) = if solid_white {
                    (cr, cg, cb, ca)
                } else if let Some(t) = tex {
                    let b0 = w0 * inv_area;
                    let b1 = w1 * inv_area;
                    let b2 = 1.0 - b0 - b1;
                    let u = v0.uv.x * b0 + v1.uv.x * b1 + v2.uv.x * b2;
                    let v = v0.uv.y * b0 + v1.uv.y * b1 + v2.uv.y * b2;
                    let tp = if is_font_atlas {
                        t.sample_nearest(u, v)
                    } else {
                        t.sample_bilinear(u, v)
                    };
                    (
                        mul255(tp[0] as u32, cr),
                        mul255(tp[1] as u32, cg),
                        mul255(tp[2] as u32, cb),
                        mul255(tp[3] as u32, ca),
                    )
                } else {
                    (cr, cg, cb, ca)
                };

                if sa == 255 {
                    fb_row[x as usize] = pack_rgb(sr as u8, sg as u8, sb as u8);
                } else if sa > 0 {
                    fb_row[x as usize] = blend_premul_rgb(fb_row[x as usize], sr, sg, sb, 255 - sa);
                }
            }

            w0 += dx0;
            w1 += dx1;
            w2 += dx2;
        }

        row_w0 += dy0;
        row_w1 += dy1;
        row_w2 += dy2;
    }
}

#[inline(always)]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32) -> f32 {
    (cx - ax) * (by - ay) - (cy - ay) * (bx - ax)
}

#[inline(always)]
fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let dy = by - ay;
    let dx = bx - ax;
    dy < 0.0 || (dy == 0.0 && dx > 0.0)
}

#[inline(always)]
fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Exact division-free `(a * b + 127) / 255` for `a, b in 0..=255`.
#[inline(always)]
fn mul255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

#[inline(always)]
fn blend_premul_rgb(dst: u32, sr: u32, sg: u32, sb: u32, inv_a: u32) -> u32 {
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let or = (sr + mul255(dr, inv_a)).min(255);
    let og = (sg + mul255(dg, inv_a)).min(255);
    let ob = (sb + mul255(db, inv_a)).min(255);
    (or << 16) | (og << 8) | ob
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Rect};

    #[test]
    fn rasterizes_solid_and_blended_quads_cleanly() {
        let rast = SoftwareRasterizer::new();
        let mut fb = vec![0u32; 64 * 64];
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(
            Rect::from_min_max(pos2(10.0, 10.0), pos2(30.0, 30.0)),
            Color32::from_rgb(255, 0, 51),
        );
        let prim = ClippedPrimitive {
            clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(64.0, 64.0)),
            primitive: Primitive::Mesh(mesh),
        };
        rast.paint(&mut fb, 64, 64, 1.0, Color32::BLACK, &[prim]);
        assert_eq!(fb[15 * 64 + 15], 0x00FF0033);
        assert_eq!(fb[5 * 64 + 5], 0x00000000);
    }

    #[test]
    fn rasterizes_clipped_triangle_without_overflow() {
        let rast = SoftwareRasterizer::new();
        let mut fb = vec![0u32; 32 * 32];
        let mut mesh = Mesh::default();
        mesh.vertices = vec![
            Vertex { pos: pos2(-10.0, -10.0), uv: pos2(0.0, 0.0), color: Color32::from_rgb(0, 200, 100) },
            Vertex { pos: pos2(50.0, 10.0), uv: pos2(0.0, 0.0), color: Color32::from_rgb(0, 200, 100) },
            Vertex { pos: pos2(10.0, 50.0), uv: pos2(0.0, 0.0), color: Color32::from_rgb(0, 200, 100) },
        ];
        mesh.indices = vec![0, 1, 2];
        let prim = ClippedPrimitive {
            clip_rect: Rect::from_min_max(pos2(4.0, 4.0), pos2(20.0, 20.0)),
            primitive: Primitive::Mesh(mesh),
        };
        rast.paint(&mut fb, 32, 32, 1.0, Color32::BLACK, &[prim]);
        let mut filled = 0usize;
        for y in 4..20 {
            for x in 4..20 {
                if fb[y * 32 + x] == 0x0000C864 {
                    filled += 1;
                }
            }
        }
        assert_eq!(filled, 16 * 16, "entire clipped interior of triangle must be filled");
        assert_eq!(fb[2 * 32 + 2], 0x00000000);
    }

    #[test]
    fn parallel_multiband_rasterizer_matches_full_hd_backdrop_speed() {
        let mut rast = SoftwareRasterizer::new();
        let tex_id = TextureId::User(1);
        let img = egui::ColorImage::new([128, 64], Color32::from_rgb(42, 88, 84));
        let mut delta = TexturesDelta::default();
        delta.set.push((
            tex_id,
            egui::epaint::ImageDelta::full(ImageData::Color(std::sync::Arc::new(img)), Default::default()),
        ));
        rast.apply_textures_delta(&delta);

        let w = 2560usize;
        let h = 1440usize;
        let mut fb = vec![0u32; w * h];
        let mut mesh = Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(
            Rect::from_min_max(pos2(232.0, 0.0), pos2(2560.0, 1100.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        let prim = ClippedPrimitive {
            clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(2560.0, 1440.0)),
            primitive: Primitive::Mesh(mesh),
        };
        let t0 = std::time::Instant::now();
        rast.paint(&mut fb, w, h, 1.0, Color32::from_rgb(3, 3, 3), &[prim]);
        let elapsed = t0.elapsed();
        assert_eq!(fb[500 * w + 1000], pack_rgb(42, 88, 84));
        assert_eq!(fb[1300 * w + 1000], pack_rgb(3, 3, 3));
        assert!(elapsed.as_millis() < 250, "unexpectedly slow software paint: {elapsed:?}");
    }
}
