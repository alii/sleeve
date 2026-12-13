//! Where the time in a long seek goes: the demuxer, or the decoding after it.
//! READ-ONLY.
//!
//! `jumpcost` says a jump across a three-hour file hesitates for seconds. This
//! splits that time in two — `format.seek` against the decoding the deck then
//! does to land frame-exact — so the fix addresses whichever one it is rather
//! than whichever is easier to change.
//!
//! `cargo run --release -p rbl-deck --example seekwhere -- <audio file>`
#![allow(clippy::pedantic, clippy::print_stdout, clippy::unwrap_used, clippy::expect_used)]

use std::time::Instant;

use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

fn main() {
    let Some(path) = std::env::args().nth(1).map(std::path::PathBuf::from) else {
        println!("usage: seekwhere <audio file>");
        return;
    };

    for mode in [SeekMode::Accurate, SeekMode::Coarse] {
        println!("== {mode:?}");
        for seconds in [10.0_f64, 60.0, 600.0, 3600.0, 10_000.0] {
            let file = std::fs::File::open(&path).unwrap();
            let stream = MediaSourceStream::new(Box::new(file), Default::default());
            let mut hint = Hint::new();
            if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
                hint.with_extension(extension);
            }
            let mut format = symphonia::default::get_probe()
                .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
                .unwrap();
            let (track, params) = rbl_audio::audio_track(format.as_ref()).unwrap();
            let track_id = track.id;
            let rate = params.sample_rate.unwrap_or(44_100);
            let total = track.num_frames.unwrap_or(0);
            if u64::from(rate) * (seconds as u64) > total {
                continue;
            }
            let mut decoder = symphonia::default::get_codecs()
                .make_audio_decoder(params, &rbl_audio::untrimmed())
                .unwrap();

            let t0 = Instant::now();
            let landed = format
                .seek(mode, SeekTo::Time { time: Time::try_from_secs_f64(seconds).unwrap(), track_id: Some(track_id) })
                .unwrap();
            let seek_ms = t0.elapsed().as_secs_f64() * 1000.0;

            // What the deck does next: decode from where the demuxer landed
            // until it reaches the frame that was actually asked for.
            let wanted = (seconds * f64::from(rate)) as i64;
            let mut at = landed.actual_ts.get();
            let t1 = Instant::now();
            decoder.reset();
            let mut packets = 0_u32;
            while at < wanted {
                let Ok(Some(packet)) = format.next_packet() else { break };
                if packet.track_id != track_id {
                    continue;
                }
                match decoder.decode(&packet) {
                    Ok(buf) => {
                        at = packet.pts.get() + buf.frames() as i64;
                        packets += 1;
                    }
                    Err(_) => break,
                }
            }
            let discard_ms = t1.elapsed().as_secs_f64() * 1000.0;
            let off = wanted - landed.actual_ts.get();
            println!(
                "  to {seconds:>7.0} s   seek {seek_ms:>8.1} ms   landed {off:>+10} frames   \
                 discard {discard_ms:>7.1} ms over {packets} packets",
            );
        }
    }
}
