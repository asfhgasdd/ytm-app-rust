//! GPU hardware-accelerated video decoder for Windows (Media Foundation + D3D11 DXVA).
//!
//! Supports **H.264 (`avc1`), VP9 (`vp9`), and AV1 (`av01`) up to 4K (3840×2160 @ 60fps)**
//! using the system GPU's hardware video decode engine + D3D11 video processor for hardware
//! NV12/P010 → BGRA color conversion.
//!
//! Feeds our bounded-RAM `HttpRangeMediaSource` directly into Media Foundation in-process via
//! `IStream` -> `MFCreateMFByteStreamOnStream` -> `MFCreateSourceReaderFromByteStream` (zero
//! local sockets, zero WinINet 403 errors, exact `User-Agent`, instant cancellation).
//!
//! All GPU / D3D11 / Media Foundation resources are created lazily ONLY while a music video
//! is actively playing, and dropped immediately when switching back to `Song` mode or closing
//! Now Playing — keeping VRAM usage at **0 MB** for the rest of the app!

#![cfg(windows)]

use crate::audio::stream_source::HttpRangeMediaSource;
use crate::model::{ResolvedVideoStream, VideoCodec};
use egui::{Color32, ColorImage};
use parking_lot::Mutex;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Once};
use symphonia::core::io::MediaSource;
use windows::core::{implement, Error, Interface, Result as WinResult, GUID, HSTRING, PROPVARIANT};
use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType,
    IMFSourceReader, MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMFByteStreamOnStream,
    MFCreateMediaType, MFCreateSourceReaderFromByteStream, MFMediaType_Video, MFStartup,
    MFVideoFormat_RGB32, MF_BYTESTREAM_CONTENT_TYPE, MF_BYTESTREAM_ORIGIN_NAME, MF_LOW_LATENCY,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION,
    MFSTARTUP_NOSOCKET,
};
use windows::Win32::System::Com::{
    CoInitializeEx, ISequentialStream_Impl, IStream, IStream_Impl, COINIT_MULTITHREADED, LOCKTYPE,
    STATFLAG, STATSTG, STGC, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
};

static MF_INIT: Once = Once::new();

fn ensure_mf_started() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    MF_INIT.call_once(|| unsafe {
        let _ = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET);
    });
}

/// In-process COM `IStream` wrapping our bounded-RAM `HttpRangeMediaSource`.
#[implement(IStream)]
struct HttpRangeComStream {
    inner: Mutex<HttpRangeMediaSource>,
    total_len: u64,
}

impl ISequentialStream_Impl for HttpRangeComStream_Impl {
    fn Read(&self, pv: *mut core::ffi::c_void, cb: u32, pcbread: *mut u32) -> windows::core::HRESULT {
        if pv.is_null() {
            return E_POINTER;
        }
        let buf = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, cb as usize) };
        let mut guard = self.inner.lock();
        let mut total = 0usize;
        while total < buf.len() {
            match guard.read(&mut buf[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(_) => break,
            }
        }
        if !pcbread.is_null() {
            unsafe {
                *pcbread = total as u32;
            }
        }
        if total < buf.len() {
            S_FALSE
        } else {
            S_OK
        }
    }

    fn Write(&self, _pv: *const core::ffi::c_void, _cb: u32, _pcbwritten: *mut u32) -> windows::core::HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for HttpRangeComStream_Impl {
    fn Seek(
        &self,
        dlibmove: i64,
        dworigin: STREAM_SEEK,
        plibnewposition: *mut u64,
    ) -> WinResult<()> {
        let pos = match dworigin {
            STREAM_SEEK_SET => SeekFrom::Start(dlibmove.max(0) as u64),
            STREAM_SEEK_CUR => SeekFrom::Current(dlibmove),
            STREAM_SEEK_END => SeekFrom::End(dlibmove),
            _ => SeekFrom::Start(dlibmove.max(0) as u64),
        };
        let mut guard = self.inner.lock();
        let new_pos = guard.seek(pos).map_err(|_| Error::from(E_NOTIMPL))?;
        if !plibnewposition.is_null() {
            unsafe {
                *plibnewposition = new_pos;
            }
        }
        Ok(())
    }

    fn SetSize(&self, _libnewsize: u64) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn CopyTo(
        &self,
        _pstm: Option<&IStream>,
        _cb: u64,
        _pcbread: *mut u64,
        _pcbwritten: *mut u64,
    ) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn Commit(&self, _grfcommitflags: &STGC) -> WinResult<()> {
        Ok(())
    }

    fn Revert(&self) -> WinResult<()> {
        Ok(())
    }

    fn LockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: &LOCKTYPE) -> WinResult<()> {
        Ok(())
    }

    fn UnlockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: u32) -> WinResult<()> {
        Ok(())
    }

    fn Stat(&self, pstatstg: *mut STATSTG, _grfstatflag: &STATFLAG) -> WinResult<()> {
        if pstatstg.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            *pstatstg = STATSTG::default();
            (*pstatstg).cbSize = self.total_len;
        }
        Ok(())
    }

    fn Clone(&self) -> WinResult<IStream> {
        Err(Error::from(E_NOTIMPL))
    }
}

pub struct MfDecodedFrame {
    pub pts_ms: u64,
    pub image: ColorImage,
}

/// GPU-accelerated Windows Media Foundation video decoder (D3D11 DXVA).
pub struct MfGpuDecoder {
    d3d_device: ID3D11Device,
    d3d_ctx: ID3D11DeviceContext,
    _dxgi_mgr: IMFDXGIDeviceManager,
    reader: IMFSourceReader,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    pub width: u32,
    pub height: u32,
    pub eof: bool,
}

impl MfGpuDecoder {
    /// Open a YouTube video stream (MP4 H.264/AV1 or WebM VP9 up to 4K) with GPU hardware decode.
    pub fn open(
        stream: &ResolvedVideoStream,
        http: &reqwest::Client,
        rt: &tokio::runtime::Handle,
        cancel: Arc<AtomicBool>,
        start_pos_ms: u64,
    ) -> Result<Self, String> {
        ensure_mf_started();
        let range_src = HttpRangeMediaSource::open_for_video(
            http.clone(),
            rt.clone(),
            stream.url.clone(),
            stream.user_agent.clone(),
            stream.content_length,
            cancel,
        )?;
        let total_len = range_src.byte_len().unwrap_or(stream.content_length.unwrap_or(0));

        let (content_type, origin_name) = match stream.codec {
            VideoCodec::Vp9 => ("video/webm", "video.webm"),
            VideoCodec::H264 | VideoCodec::Av1 => ("video/mp4", "video.mp4"),
        };

        unsafe {
            // 1. Wrap our in-process HTTP range reader in a COM IStream -> IMFByteStream
            let com_stream: IStream = HttpRangeComStream {
                inner: Mutex::new(range_src),
                total_len,
            }
            .into();
            let byte_stream = MFCreateMFByteStreamOnStream(&com_stream)
                .map_err(|e| format!("MFCreateMFByteStreamOnStream failed: {e}"))?;
            if let Ok(bs_attrs) = byte_stream.cast::<IMFAttributes>() {
                let _ = bs_attrs.SetString(&MF_BYTESTREAM_CONTENT_TYPE, &HSTRING::from(content_type));
                let _ = bs_attrs.SetString(&MF_BYTESTREAM_ORIGIN_NAME, &HSTRING::from(origin_name));
            }

            // 2. Create a D3D11 hardware device dedicated to video decode + color conversion
            let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut d3d_device: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                Some(&mut d3d_ctx),
            )
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

            let d3d_device = d3d_device.ok_or_else(|| "D3D11 device is null".to_string())?;
            let d3d_ctx = d3d_ctx.ok_or_else(|| "D3D11 context is null".to_string())?;

            if let Ok(mt) = d3d_device.cast::<ID3D10Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            // 3. Bind the D3D11 device to a Media Foundation DXGI Device Manager
            let mut reset_token = 0u32;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr)
                .map_err(|e| format!("MFCreateDXGIDeviceManager failed: {e}"))?;
            let dxgi_mgr = dxgi_mgr.ok_or_else(|| "DXGI manager is null".to_string())?;
            dxgi_mgr
                .ResetDevice(&d3d_device, reset_token)
                .map_err(|e| format!("DXGI ResetDevice failed: {e}"))?;

            // 4. Configure SourceReader for GPU hardware transforms + hardware video processing
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 4)
                .map_err(|e| format!("MFCreateAttributes failed: {e}"))?;
            let attrs = attrs.ok_or_else(|| "MF attributes is null".to_string())?;
            let _ = attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &dxgi_mgr);
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);

            let reader = MFCreateSourceReaderFromByteStream(&byte_stream, &attrs)
                .map_err(|e| format!("MFCreateSourceReaderFromByteStream failed: {e}"))?;

            let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
            reader
                .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true)
                .map_err(|e| format!("MF SetStreamSelection(video) failed: {e}"))?;

            // 5. Request GPU-converted RGB32 (BGRA) output so NV12 / P010 10-bit HDR -> BGRA runs on GPU
            let out_type: IMFMediaType =
                MFCreateMediaType().map_err(|e| format!("MFCreateMediaType failed: {e}"))?;
            out_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| format!("SetGUID(major) failed: {e}"))?;
            out_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| format!("SetGUID(RGB32) failed: {e}"))?;
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    &out_type,
                )
                .map_err(|e| format!("SetCurrentMediaType(RGB32) failed: {e}"))?;

            let (width, height) = read_frame_size(&reader).unwrap_or((stream.width, stream.height));

            let mut dec = Self {
                d3d_device,
                d3d_ctx,
                _dxgi_mgr: dxgi_mgr,
                reader,
                staging: None,
                width,
                height,
                eof: false,
            };

            if start_pos_ms > 500 {
                let _ = dec.seek(start_pos_ms);
            }
            Ok(dec)
        }
    }

    pub fn seek(&mut self, target_ms: u64) -> bool {
        unsafe {
            let _ = self.reader.Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32);
            let prop = PROPVARIANT::from((target_ms as i64).saturating_mul(10_000));
            let ok = self
                .reader
                .SetCurrentPosition(&GUID::zeroed(), &prop)
                .is_ok();
            if ok {
                self.eof = false;
            }
            ok
        }
    }

    /// Decode the next display-order frame on the GPU and copy it into a `ColorImage`.
    pub fn read_next_frame(&mut self, max_out_w: u32) -> Result<Option<MfDecodedFrame>, String> {
        if self.eof {
            return Ok(None);
        }
        unsafe {
            loop {
                let mut flags = 0u32;
                let mut timestamp_100ns = 0i64;
                let mut sample = None;

                self.reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp_100ns),
                        Some(&mut sample),
                    )
                    .map_err(|e| format!("MF ReadSample failed: {e}"))?;

                if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0 {
                    if let Some((w, h)) = read_frame_size(&self.reader) {
                        self.width = w;
                        self.height = h;
                    }
                }
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    self.eof = true;
                    return Ok(None);
                }

                let Some(sample) = sample else {
                    continue;
                };
                let pts_ms = (timestamp_100ns.max(0) as u64) / 10_000;

                let buffer = sample
                    .GetBufferByIndex(0)
                    .or_else(|_| sample.ConvertToContiguousBuffer())
                    .map_err(|e| format!("MF GetBuffer failed: {e}"))?;

                let image = if let Ok(dxgi_buf) = buffer.cast::<IMFDXGIBuffer>() {
                    self.readback_dxgi_texture(&dxgi_buf, max_out_w)?
                } else if let Ok(buf2d) = buffer.cast::<IMF2DBuffer>() {
                    read_2d_buffer(&buf2d, self.width as usize, self.height as usize, max_out_w)?
                } else {
                    read_linear_buffer(
                        &buffer,
                        self.width as usize,
                        self.height as usize,
                        max_out_w,
                    )?
                };

                return Ok(Some(MfDecodedFrame { pts_ms, image }));
            }
        }
    }

    unsafe fn readback_dxgi_texture(
        &mut self,
        dxgi_buf: &IMFDXGIBuffer,
        max_out_w: u32,
    ) -> Result<ColorImage, String> {
        let mut tex_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        dxgi_buf
            .GetResource(&ID3D11Texture2D::IID, &mut tex_ptr)
            .map_err(|e| format!("IMFDXGIBuffer::GetResource failed: {e}"))?;
        let src_tex: ID3D11Texture2D = ID3D11Texture2D::from_raw(tex_ptr);
        let subresource = dxgi_buf.GetSubresourceIndex().unwrap_or(0);

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut desc);
        let tex_w = desc.Width;
        let tex_h = desc.Height;
        let visible_w = (self.width.min(tex_w)).max(1);
        let visible_h = (self.height.min(tex_h)).max(1);

        let need_new = match self.staging {
            Some((_, sw, sh)) => sw != tex_w || sh != tex_h,
            None => true,
        };
        if need_new {
            let mut sdesc = desc;
            sdesc.MipLevels = 1;
            sdesc.ArraySize = 1;
            sdesc.Usage = D3D11_USAGE_STAGING;
            sdesc.BindFlags = 0;
            sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            sdesc.MiscFlags = 0;
            let mut stex: Option<ID3D11Texture2D> = None;
            self.d3d_device
                .CreateTexture2D(&sdesc, None, Some(&mut stex))
                .map_err(|e| format!("CreateTexture2D(staging) failed: {e}"))?;
            self.staging = stex.map(|t| (t, tex_w, tex_h));
        }

        let (ref staging_tex, _, _) = self
            .staging
            .as_ref()
            .ok_or_else(|| "Staging texture missing".to_string())?;

        self.d3d_ctx
            .CopySubresourceRegion(staging_tex, 0, 0, 0, 0, &src_tex, subresource, None);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        self.d3d_ctx
            .Map(staging_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| format!("D3D11 Map(staging) failed: {e}"))?;

        let img = bgra_rows_to_color_image(
            mapped.pData as *const u8,
            mapped.RowPitch as isize,
            visible_w as usize,
            visible_h as usize,
            max_out_w as usize,
        );

        self.d3d_ctx.Unmap(staging_tex, 0);
        Ok(img)
    }
}

unsafe fn read_frame_size(reader: &IMFSourceReader) -> Option<(u32, u32)> {
    let mt = reader
        .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
        .ok()?;
    let packed = mt.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
    let w = (packed >> 32) as u32;
    let h = (packed & 0xFFFF_FFFF) as u32;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

unsafe fn read_2d_buffer(
    buf2d: &IMF2DBuffer,
    width: usize,
    height: usize,
    max_out_w: u32,
) -> Result<ColorImage, String> {
    let mut scan0: *mut u8 = std::ptr::null_mut();
    let mut pitch: i32 = 0;
    buf2d
        .Lock2D(&mut scan0, &mut pitch)
        .map_err(|e| format!("IMF2DBuffer::Lock2D failed: {e}"))?;
    let img = bgra_rows_to_color_image(scan0, pitch as isize, width, height, max_out_w as usize);
    let _ = buf2d.Unlock2D();
    Ok(img)
}

unsafe fn read_linear_buffer(
    buf: &windows::Win32::Media::MediaFoundation::IMFMediaBuffer,
    width: usize,
    height: usize,
    max_out_w: u32,
) -> Result<ColorImage, String> {
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut cur_len: u32 = 0;
    buf.Lock(&mut ptr, None, Some(&mut cur_len))
        .map_err(|e| format!("IMFMediaBuffer::Lock failed: {e}"))?;
    let expected_pitch = (width * 4) as isize;
    let img = if (cur_len as usize) >= width * height * 4 {
        bgra_rows_to_color_image(ptr, expected_pitch, width, height, max_out_w as usize)
    } else {
        ColorImage::new([width.max(1), height.max(1)], Color32::BLACK)
    };
    let _ = buf.Unlock();
    Ok(img)
}

/// Fast `u32`-word BGRA (MFVideoFormat_RGB32) -> `egui::ColorImage` swizzle with optional 2× downscale
/// when decoding 4K into a smaller non-fullscreen viewport.
unsafe fn bgra_rows_to_color_image(
    base: *const u8,
    pitch: isize,
    width: usize,
    height: usize,
    max_out_w: usize,
) -> ColorImage {
    let step = if max_out_w > 0 && width >= max_out_w.saturating_mul(2) && width >= 2560 {
        2usize
    } else {
        1usize
    };
    let out_w = (width / step).max(1);
    let out_h = (height / step).max(1);
    let mut pixels: Vec<Color32> = Vec::with_capacity(out_w * out_h);
    let dst_ptr = pixels.as_mut_ptr() as *mut u32;

    if step == 1 {
        let mut row_tmp = vec![0u32; out_w];
        for y in 0..out_h {
            // Fast streaming memcpy from GPU staging row into L1-cached buffer, then 1-word BGRA->RGBA swizzle!
            let src = base.offset(y as isize * pitch) as *const u32;
            std::ptr::copy_nonoverlapping(src, row_tmp.as_mut_ptr(), out_w);
            let dst = dst_ptr.add(y * out_w);
            for x in 0..out_w {
                let bgra = *row_tmp.get_unchecked(x);
                // Little-endian BGRA [B, G, R, A] -> RGBA [R, G, B, 255]
                let rb = ((bgra & 0x00FF_0000) >> 16) | ((bgra & 0x0000_00FF) << 16);
                let g = bgra & 0x0000_FF00;
                *dst.add(x) = rb | g | 0xFF00_0000;
            }
        }
    } else {
        let mut row_tmp = vec![0u32; width];
        for y in 0..out_h {
            let src = base.offset((y * 2) as isize * pitch) as *const u32;
            std::ptr::copy_nonoverlapping(src, row_tmp.as_mut_ptr(), width);
            let dst = dst_ptr.add(y * out_w);
            for x in 0..out_w {
                let bgra = *row_tmp.get_unchecked(x * 2);
                let rb = ((bgra & 0x00FF_0000) >> 16) | ((bgra & 0x0000_00FF) << 16);
                let g = bgra & 0x0000_FF00;
                *dst.add(x) = rb | g | 0xFF00_0000;
            }
        }
    }
    pixels.set_len(out_w * out_h);

    ColorImage {
        size: [out_w, out_h],
        pixels,
    }
}
