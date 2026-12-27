//! Trimming without re-encoding: copies the packets between two times into a new file of the same kind. Video cuts
//! start at the keyframe at or before the chosen start (like the Photos app's fast trim). Also the H.264 encoder, and a live
//! picture as a stream a TV can play.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use ffmpeg_next as ff;

use super::player::open_input;

pub fn trim(input: &Path, output: &Path, start_ms: u64, end_ms: u64) -> Result<(), String> {
    let mut ictx = open_input(input)?;
    let mut octx =
        ff::format::output(&output).map_err(|e| format!("Could not create the file: {e}"))?;

    // Map input streams to output streams (video, audio and subtitles; data streams and attachments are left out).
    let mut map: Vec<Option<usize>> = vec![None; ictx.nb_streams() as usize];
    let mut next = 0;
    for ist in ictx.streams() {
        let medium = ist.parameters().medium();
        if !matches!(
            medium,
            ff::media::Type::Video | ff::media::Type::Audio | ff::media::Type::Subtitle
        ) {
            continue;
        }
        if ist
            .disposition()
            .contains(ff::format::stream::Disposition::ATTACHED_PIC)
        {
            continue;
        }
        let mut ost = octx
            .add_stream(ff::encoder::find(ff::codec::Id::None))
            .map_err(|e| e.to_string())?;
        ost.set_parameters(ist.parameters());
        ost.set_time_base(ist.time_base());
        map[ist.index()] = Some(next);
        next += 1;
    }
    if next == 0 {
        return Err("nothing to copy".into());
    }
    octx.set_metadata(ictx.metadata().to_owned());
    octx.write_header()
        .map_err(|e| format!("This kind of file can't be trimmed here: {e}"))?;

    let start = start_ms as f64 / 1000.0;
    let end = end_ms as f64 / 1000.0;
    if start > 0.0 {
        ictx.seek((start * f64::from(ff::ffi::AV_TIME_BASE)) as i64, ..)
            .map_err(|e| e.to_string())?;
    }
    // The first copied packet's time becomes 0 for every stream, so they stay in sync.
    let mut offset: Option<f64> = None;
    let mut done = vec![false; map.len()];
    let out_tbs: Vec<ff::Rational> = octx.streams().map(|s| s.time_base()).collect();

    for (ist, mut pkt) in ictx.packets() {
        let i = ist.index();
        let Some(o) = map[i] else { continue };
        if done[i] {
            if done.iter().zip(&map).all(|(d, m)| *d || m.is_none()) {
                break;
            }
            continue;
        }
        let tb = f64::from(ist.time_base());
        let Some(ts) = pkt.pts().or(pkt.dts()) else {
            continue;
        };
        let t = ts as f64 * tb;
        if t > end {
            done[i] = true;
            continue;
        }
        let base = *offset.get_or_insert(t.min(start));
        let shift = (base / tb).round() as i64;
        pkt.set_pts(pkt.pts().map(|p| p - shift));
        pkt.set_dts(pkt.dts().map(|d| d - shift));
        pkt.rescale_ts(ist.time_base(), out_tbs[o]);
        pkt.set_position(-1);
        pkt.set_stream(o);
        if pkt.dts().is_some_and(|d| d < 0) && ist.parameters().medium() != ff::media::Type::Video {
            continue;
        }
        pkt.write_interleaved(&mut octx)
            .map_err(|e| e.to_string())?;
    }
    octx.write_trailer().map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens a video encoder: Windows' Media Foundation H.264, else OpenH264, else MPEG-4. `global` is for a container that keeps the
/// stream's header apart (MP4).
pub fn open_video_encoder(
    w: u32,
    h: u32,
    fps: i32,
    global: bool,
) -> Result<ff::encoder::Video, String> {
    let mut last = String::from("no H.264 encoder");
    for (name, pix) in [
        ("h264_mf", ff::format::Pixel::NV12),
        ("libopenh264", ff::format::Pixel::YUV420P),
        ("mpeg4", ff::format::Pixel::YUV420P),
    ] {
        let Some(codec) = ff::encoder::find_by_name(name) else {
            continue;
        };
        let ctx = ff::codec::context::Context::new_with_codec(codec);
        let Ok(mut enc) = ctx.encoder().video() else {
            continue;
        };
        enc.set_width(w);
        enc.set_height(h);
        enc.set_format(pix);
        enc.set_time_base((1, fps));
        enc.set_frame_rate(Some((fps, 1)));
        // About 0.12 bits per pixel per frame: 1080p at 30 fps is about 7.5 Mbit/s.
        enc.set_bit_rate(((f64::from(w) * f64::from(h) * f64::from(fps)) * 0.12) as usize);
        enc.set_gop((fps * 2) as u32);
        enc.set_max_b_frames(0);
        if global {
            enc.set_flags(ff::codec::flag::Flags::GLOBAL_HEADER);
        }
        let mut dict = ff::Dictionary::new();
        if name == "h264_mf" {
            dict.set("hw_encoding", "1");
            dict.set("scenario", "display_remoting");
        }
        match enc.open_as_with(codec, dict) {
            Ok(opened) => return Ok(opened),
            Err(e) => last = format!("{name}: {e}"),
        }
    }
    Err(format!("Could not start the video encoder ({last})"))
}

/// The picture a TV gets: the size and the rate every TV plays.
const LIVE_W: u32 = 1920;
const LIVE_H: u32 = 1080;
const LIVE_FPS: i32 = 30;

/// Draws pictures of any size into the middle of a black one of the live stream's size.
struct Fitter {
    canvas: ff::frame::Video,
    from: Option<(ff::frame::Video, ff::software::scaling::Context)>,
}

impl Fitter {
    fn new() -> Self {
        let mut canvas = ff::frame::Video::new(ff::format::Pixel::BGRA, LIVE_W, LIVE_H);
        canvas.data_mut(0).fill(0);
        Fitter { canvas, from: None }
    }

    /// Draws `px`: `w` by `h`, BGRA rows from the top.
    fn draw(&mut self, w: u32, h: u32, px: &[u8]) -> Result<(), String> {
        let row = w as usize * 4;
        if w == 0 || h == 0 || px.len() < row * h as usize {
            return Ok(());
        }
        let same = matches!(&self.from, Some((f, _)) if f.width() == w && f.height() == h);
        if !same {
            let scale = (f64::from(LIVE_W) / f64::from(w)).min(f64::from(LIVE_H) / f64::from(h));
            let side = |of: u32, most: u32| ((f64::from(of) * scale) as u32 & !1).clamp(2, most);
            let scaler = ff::software::scaling::Context::get(
                ff::format::Pixel::BGRA,
                w,
                h,
                ff::format::Pixel::BGRA,
                side(w, LIVE_W),
                side(h, LIVE_H),
                ff::software::scaling::Flags::BILINEAR,
            )
            .map_err(|e| e.to_string())?;
            self.from = Some((ff::frame::Video::new(ff::format::Pixel::BGRA, w, h), scaler));
            self.canvas.data_mut(0).fill(0);
        }
        let Some((from, scaler)) = &mut self.from else {
            return Ok(());
        };
        let stride = from.stride(0);
        for (line, src) in from
            .data_mut(0)
            .chunks_mut(stride)
            .zip(px.chunks_exact(row))
        {
            line[..row].copy_from_slice(src);
        }
        let mut fitted = ff::frame::Video::empty();
        scaler.run(from, &mut fitted).map_err(|e| e.to_string())?;
        let (fw, fh) = (fitted.width() as usize, fitted.height() as usize);
        let left = (LIVE_W as usize - fw) / 2 * 4;
        let top = (LIVE_H as usize - fh) / 2;
        let (to_stride, from_stride) = (self.canvas.stride(0), fitted.stride(0));
        let to = self.canvas.data_mut(0);
        for y in 0..fh {
            let at = (top + y) * to_stride + left;
            let src = &fitted.data(0)[y * from_stride..][..fw * 4];
            to[at..at + fw * 4].copy_from_slice(src);
        }
        Ok(())
    }
}

/// Sends a live picture to `out` as an MPEG transport stream (H.264, no sound), until `stop` is set or `out` fails: the TV went
/// away. `grab` is called for each frame and draws it: a width, a height, and BGRA rows from the top. When it draws nothing the
/// last picture stays.
// `grab` hands each frame to a callback, so nothing is copied.
#[allow(clippy::type_complexity)]
pub fn stream_live(
    out: Box<dyn Write + Send>,
    stop: &AtomicBool,
    grab: &mut dyn FnMut(&mut dyn FnMut(u32, u32, &[u8])),
) -> Result<(), String> {
    super::player::init()?;
    let io = ff::format::context::StreamIo::from_write(out).map_err(|e| e.to_string())?;
    let mut octx =
        ff::format::output_to_stream(io, None, Some("mpegts")).map_err(|e| e.to_string())?;
    let mut enc = open_video_encoder(LIVE_W, LIVE_H, LIVE_FPS, false)?;
    let index = {
        let mut ost = octx
            .add_stream(ff::encoder::find(ff::codec::Id::H264))
            .map_err(|e| e.to_string())?;
        ost.set_parameters(&enc);
        ost.set_time_base((1, LIVE_FPS));
        ost.index()
    };
    // Each picture goes out as soon as it is ready.
    let mut options = ff::Dictionary::new();
    options.set("flush_packets", "1");
    octx.write_header_with(options).map_err(|e| e.to_string())?;
    let out_tb = octx
        .stream(index)
        .map(|s| s.time_base())
        .ok_or("the stream did not start")?;
    let mut to_yuv = ff::software::scaling::Context::get(
        ff::format::Pixel::BGRA,
        LIVE_W,
        LIVE_H,
        enc.format(),
        LIVE_W,
        LIVE_H,
        ff::software::scaling::Flags::BILINEAR,
    )
    .map_err(|e| e.to_string())?;

    let mut fitter = Fitter::new();
    let started = Instant::now();
    let mut last = -1;
    let mut pkt = ff::Packet::empty();
    while !stop.load(Relaxed) {
        let pts = (started.elapsed().as_secs_f64() * f64::from(LIVE_FPS)) as i64;
        if pts <= last {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        last = pts;
        let mut drawn = Ok(());
        grab(&mut |w, h, px| drawn = fitter.draw(w, h, px));
        drawn?;
        let mut yuv = ff::frame::Video::empty();
        to_yuv
            .run(&fitter.canvas, &mut yuv)
            .map_err(|e| e.to_string())?;
        yuv.set_pts(Some(pts));
        enc.send_frame(&yuv).map_err(|e| e.to_string())?;
        while enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(index);
            pkt.rescale_ts((1, LIVE_FPS), out_tb);
            pkt.write_interleaved(&mut octx)
                .map_err(|e| e.to_string())?;
        }
    }
    let _ = octx.write_trailer();
    Ok(())
}
