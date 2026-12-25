//! Hardware prototype CLI.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use image::imageops::{self, FilterType};
use ttpal::benchmark::{self, Report, percentile};
use ttpal::devices::discovery::{DiscoveredDevice, discover};
use ttpal::devices::thermaltake::ThermaltakeLcd;
use ttpal::devices::thermaltake::protocol::{Command, coolant_temperature};
use ttpal::devices::{DisplayDriver, EncodedFrame};
use ttpal::patterns::{self, Pattern};
use ttpal::{encoder, system};

/// The panels are reported to fall back to their own screen without new frames.
const STATIC_REFRESH: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(version, about = "TTPal hardware prototype for Thermaltake LCDs")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List LCDs and their HID interfaces (sends nothing to the devices)
    Devices,
    /// Send read-only queries: serial, firmware and status
    Inspect {
        #[command(flatten)]
        target: Target,
    },
    /// Show generated test patterns
    TestPattern {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        stream: Stream,
        /// Show one pattern instead of cycling through all of them
        #[arg(long)]
        pattern: Option<Pattern>,
        /// Seconds per pattern
        #[arg(long, default_value_t = 4)]
        seconds: u64,
    },
    /// Show an image file, scaled to fit
    Image {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        stream: Stream,
        #[arg(long)]
        file: PathBuf,
        #[arg(long, default_value_t = 30)]
        seconds: u64,
    },
    /// Stream a generated animation and report host-side measurements
    #[command(visible_alias = "animate")]
    Benchmark {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        stream: Stream,
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=60))]
        fps: u32,
        /// Duration in seconds
        #[arg(long, default_value_t = 60)]
        duration: u64,
        /// Noisy pictures that produce large JPEGs
        #[arg(long)]
        complex: bool,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct Target {
    /// Device ID from `devices`; a unique prefix such as `233c` is enough
    #[arg(long)]
    device: Option<String>,
    /// Use every supported device at once
    #[arg(long)]
    all: bool,
}

#[derive(Args, Clone, Copy)]
struct Stream {
    /// JPEG quality
    #[arg(long, default_value_t = 85, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: u8,
    /// Set the backlight first (0-100)
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    brightness: Option<u8>,
    /// Send the stream mode command (1B 08) first
    #[arg(long)]
    stream_mode: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    // Finish the current frame on Ctrl+C rather than leaving it half sent.
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;

    match cli.command {
        Cmd::Devices => list_devices(),
        Cmd::Inspect { target } => {
            for (id, lcd) in connect(&target)? {
                inspect(&id, &lcd);
            }
            Ok(())
        }
        Cmd::TestPattern {
            target,
            stream,
            pattern,
            seconds,
        } => {
            let font = patterns::load_font();
            for_each_device(&target, stream, |id, lcd| {
                let caps = lcd.capabilities();
                let selected = pattern.map_or(Pattern::ALL.to_vec(), |p| vec![p]);
                for pattern in selected {
                    let label = id.split('-').next().unwrap_or(id);
                    let img =
                        patterns::render(pattern, caps.width, caps.height, label, font.as_ref());
                    let jpeg = encoder::encode_jpeg(&img, stream.quality)?;
                    show(id, &format!("{pattern:?}"), lcd, jpeg, seconds, &stop)?;
                }
                Ok(())
            })
        }
        Cmd::Image {
            target,
            stream,
            file,
            seconds,
        } => {
            let source = image::open(&file)
                .with_context(|| format!("cannot read {}", file.display()))?
                .to_rgb8();
            for_each_device(&target, stream, |id, lcd| {
                let caps = lcd.capabilities();
                let jpeg =
                    encoder::encode_jpeg(&fit(&source, caps.width, caps.height), stream.quality)?;
                show(id, "image", lcd, jpeg, seconds, &stop)
            })
        }
        Cmd::Benchmark {
            target,
            stream,
            fps,
            duration,
            complex,
        } => {
            let font = patterns::load_font();
            let options = benchmark::Options {
                fps,
                duration: Duration::from_secs(duration),
                quality: stream.quality,
                complex,
            };
            let (cpu, started) = (system::cpu_time(), Instant::now());
            let memory_before = system::working_set();
            let result = for_each_device(&target, stream, |id, lcd| {
                let report = benchmark::run(lcd, options, font.as_ref(), &stop);
                print_report(id, options, &report);
                match report.aborted {
                    Some(reason) => bail!("stopped early: {reason}"),
                    None => Ok(()),
                }
            });
            // Nothing was streamed, e.g. the device could not be opened.
            if started.elapsed() < Duration::from_secs(1) {
                return result;
            }
            let busy = (system::cpu_time() - cpu).as_secs_f64() / started.elapsed().as_secs_f64();
            let cores = std::thread::available_parallelism().map_or(1, usize::from);
            println!(
                "process: {:.2}% of one core ({:.3}% of the machine), working set {:.1} -> {:.1} MB",
                busy * 100.0,
                busy * 100.0 / cores as f64,
                memory_before as f64 / 1e6,
                system::working_set() as f64 / 1e6,
            );
            result
        }
    }
}

fn list_devices() -> Result<()> {
    let devices = discover()?;
    if devices.is_empty() {
        println!("No HID devices with vendor ID 264A found.");
    }
    for d in &devices {
        println!("{}", d.id);
        println!("  VID:PID       {:04X}:{:04X}", d.vendor_id, d.product_id);
        println!(
            "  Manufacturer  {}",
            d.manufacturer.as_deref().unwrap_or("-")
        );
        println!("  Product       {}", d.product.as_deref().unwrap_or("-"));
        println!("  Serial        {}", d.serial.as_deref().unwrap_or("-"));
        match d.profile {
            Some(p) => println!(
                "  Profile       {} ({}x{}, {:?})",
                p.name, p.capabilities.width, p.capabilities.height, p.capabilities.shape
            ),
            None => println!("  Profile       unsupported"),
        }
        for i in &d.interfaces {
            println!(
                "  Interface {}   usage {:04X}:{:04X}, {}",
                i.number,
                i.usage_page,
                i.usage,
                if i.accessible {
                    "accessible"
                } else {
                    "NOT accessible"
                }
            );
            match i.reports {
                Some(r) => println!(
                    "    reports     input {} B, output {} B, feature {} B (including report ID)",
                    r.input, r.output, r.feature
                ),
                None => println!("    reports     unavailable"),
            }
            println!("    path        {}", i.path.to_string_lossy());
        }
    }
    if system::vendor_software_running() {
        println!("\nTT RGB PLUS is running. Close it before sending anything to an LCD.");
    }
    Ok(())
}

fn select(target: &Target) -> Result<Vec<DiscoveredDevice>> {
    let mut devices = discover()?;
    devices.retain(|d| d.profile.is_some());
    if let Some(prefix) = &target.device {
        let prefix = prefix.to_ascii_lowercase();
        devices.retain(|d| d.id.starts_with(&prefix));
        if devices.len() > 1 {
            bail!("'{prefix}' matches several devices; use the full ID");
        }
    }
    if devices.is_empty() {
        bail!("no matching supported LCD found");
    }
    Ok(devices)
}

fn connect(target: &Target) -> Result<Vec<(String, ThermaltakeLcd)>> {
    if system::vendor_software_running() {
        bail!("TT RGB PLUS is running and controls the same LCDs; close it first");
    }
    select(target)?
        .into_iter()
        .map(|d| {
            let mut lcd = ThermaltakeLcd::new(&d)?;
            lcd.connect().with_context(|| d.id.clone())?;
            Ok((d.id, lcd))
        })
        .collect()
}

fn inspect(id: &str, lcd: &ThermaltakeLcd) {
    println!("{id}");
    for (name, command) in [
        ("serial", Command::QuerySerial),
        ("firmware", Command::QueryFirmware),
        ("status", Command::QueryStatus),
    ] {
        match lcd.query(command) {
            Ok(reply) => {
                let head = &reply[..reply.len().min(32)];
                let text: String = head
                    .iter()
                    .map(|b| {
                        if b.is_ascii_graphic() {
                            *b as char
                        } else {
                            '.'
                        }
                    })
                    .collect();
                println!("  {name:<9} {head:02x?}  {text}");
                if command == Command::QueryStatus
                    && let Some(t) = coolant_temperature(&reply)
                {
                    println!("  coolant   {t:.2} C (meaningful on 233C only)");
                }
            }
            Err(e) => println!("  {name:<9} {e}"),
        }
    }
}

/// Runs `work` on one thread per device, so one failure cannot stop the others.
fn for_each_device(
    target: &Target,
    stream: Stream,
    work: impl Fn(&str, &mut ThermaltakeLcd) -> Result<()> + Sync,
) -> Result<()> {
    let devices = connect(target)?;
    let work = &work;
    let failed = std::thread::scope(|scope| {
        let threads: Vec<_> = devices
            .into_iter()
            .map(|(id, mut lcd)| {
                scope.spawn(move || {
                    let result = prepare(&lcd, stream).and_then(|()| work(&id, &mut lcd));
                    if let Err(e) = &result {
                        eprintln!("{id}: {e:#}");
                    }
                    result.is_err()
                })
            })
            .collect();
        threads
            .into_iter()
            .filter_map(|t| t.join().unwrap_or(true).then_some(()))
            .count()
    });
    if failed > 0 {
        bail!("{failed} device(s) failed");
    }
    Ok(())
}

fn prepare(lcd: &ThermaltakeLcd, stream: Stream) -> Result<()> {
    if stream.stream_mode {
        lcd.command(Command::StreamMode)?;
    }
    if let Some(percent) = stream.brightness {
        lcd.command(Command::Brightness(percent))?;
    }
    Ok(())
}

fn show(
    id: &str,
    name: &str,
    lcd: &mut ThermaltakeLcd,
    jpeg: Vec<u8>,
    seconds: u64,
    stop: &AtomicBool,
) -> Result<()> {
    let frame = EncodedFrame { jpeg };
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut first = true;
    while !stop.load(Ordering::Relaxed) {
        let receipt = lcd.send_frame(&frame)?;
        if std::mem::take(&mut first) {
            println!(
                "{id}: {name}, {} bytes, transfer {:.2} ms, reply {}",
                frame.jpeg.len(),
                ms(receipt.transfer),
                receipt
                    .acknowledged
                    .map_or("none".into(), |d| format!("after {:.2} ms", ms(d)))
            );
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // Short sleeps keep Ctrl+C responsive.
        let next = Instant::now() + left.min(STATIC_REFRESH);
        while Instant::now() < next && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if Instant::now() >= until {
            break;
        }
    }
    Ok(())
}

/// Scales to fit and centres on black.
fn fit(source: &image::RgbImage, w: u32, h: u32) -> image::RgbImage {
    let scale = (w as f32 / source.width() as f32).min(h as f32 / source.height() as f32);
    let size = |v: u32, max| ((v as f32 * scale).round() as u32).clamp(1, max);
    let (sw, sh) = (size(source.width(), w), size(source.height(), h));
    let scaled = imageops::resize(source, sw, sh, FilterType::Lanczos3);
    let mut canvas = image::RgbImage::new(w, h);
    imageops::replace(
        &mut canvas,
        &scaled,
        i64::from((w - sw) / 2),
        i64::from((h - sh) / 2),
    );
    canvas
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn print_report(id: &str, options: benchmark::Options, r: &Report) {
    let line = |v: &[Duration]| match (percentile(v, 50), percentile(v, 95), percentile(v, 100)) {
        (Some(p50), Some(p95), Some(max)) => {
            format!(
                "p50 {:.2}  p95 {:.2}  max {:.2} ms",
                ms(p50),
                ms(p95),
                ms(max)
            )
        }
        _ => "no data".into(),
    };
    // One write, so reports from parallel devices do not mix.
    println!(
        "{id}: target {} FPS, {} frames\n  submitted {} ({:.2} FPS), replies {}, failed {}, dropped {}\n  \
         JPEG      p50 {} B  max {} B\n  encode    {}\n  transfer  {}\n  reply     {}\n  interval  {}",
        options.fps,
        if options.complex { "complex" } else { "simple" },
        r.submitted,
        r.fps(),
        r.acknowledged,
        r.failed,
        r.dropped,
        percentile(&r.jpeg_bytes, 50).unwrap_or(0),
        percentile(&r.jpeg_bytes, 100).unwrap_or(0),
        line(&r.encode),
        line(&r.transfer),
        line(&r.ack),
        line(&r.interval),
    );
}
