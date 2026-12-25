//! Hardware prototype CLI.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use omni_lcd::benchmark::{self, Report, percentile};
use omni_lcd::devices::catalog;
use omni_lcd::devices::discovery::{DiscoveredDevice, discover, survey};
use omni_lcd::devices::thermaltake::ThermaltakeLcd;
use omni_lcd::devices::thermaltake::protocol::{Command, coolant_temperature};
use omni_lcd::devices::{DisplayDriver, EncodedFrame};
use omni_lcd::media::RenderOptions;
use omni_lcd::media::transform::{Rotation, Scaling, Transform};
use omni_lcd::patterns::{self, Pattern};
use omni_lcd::player::{Media, Player};
use omni_lcd::sensors::Sensors;
use omni_lcd::{encoder, system};

/// The panels are reported to fall back to their own screen without new frames.
const STATIC_REFRESH: Duration = Duration::from_secs(1);

#[derive(Parser)]
#[command(version, about = "Omni LCD hardware prototype for Thermaltake LCDs")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List LCDs and their HID interfaces (sends nothing to the devices)
    Devices,
    /// Describe USB devices of all manufacturers, to request support for a display
    /// (sends nothing to the devices and shows no serial numbers)
    Report {
        /// Print an entry for devices/devices.json instead, for one USB ID
        #[arg(long, value_name = "VID:PID", value_parser = usb_id)]
        entry: Option<(u16, u16)>,
    },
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
    /// Play a PNG, JPEG, BMP, GIF or WebP file
    #[command(visible_alias = "image")]
    Play {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        stream: Stream,
        #[command(flatten)]
        media: MediaArgs,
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

#[derive(Args)]
struct MediaArgs {
    #[arg(long)]
    file: PathBuf,
    #[arg(long, value_enum, default_value = "fit")]
    scaling: ScalingArg,
    /// Picture size for `--scaling manual`; 1 just covers the display
    #[arg(long, default_value_t = 1.0)]
    zoom: f64,
    /// Horizontal offset in pixels for `--scaling manual`
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    x: f64,
    /// Vertical offset in pixels for `--scaling manual`
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    y: f64,
    /// Visible part: -1 left, 0 middle, 1 right
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    align_x: f64,
    /// Visible part: -1 top, 0 middle, 1 bottom
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    align_y: f64,
    /// How the display is mounted: 0, 90, 180 or 270 turns the final picture
    #[arg(long, default_value = "0", value_parser = parse_rotation)]
    orientation: Rotation,
    /// Clockwise rotation: 0, 90, 180 or 270
    #[arg(long, default_value = "0", value_parser = parse_rotation)]
    rotate: Rotation,
    #[arg(long)]
    flip_horizontal: bool,
    #[arg(long)]
    flip_vertical: bool,
    /// Background colour as RRGGBB
    #[arg(long, default_value = "000000", value_parser = parse_color)]
    background: Color,
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    /// Upper limit; slower media is not sent more often
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=60))]
    max_fps: u32,
    /// Play once and keep the last frame
    #[arg(long)]
    once: bool,
    /// Memory limit for encoded frames, per display
    #[arg(long, default_value_t = 16)]
    cache_mb: usize,
}

#[derive(Clone, Copy, ValueEnum)]
enum ScalingArg {
    Fit,
    Fill,
    Stretch,
    CenterCrop,
    Manual,
}

#[derive(Clone, Copy)]
struct Color([u8; 3]);

fn parse_rotation(text: &str) -> Result<Rotation, String> {
    match text {
        "0" => Ok(Rotation::R0),
        "90" => Ok(Rotation::R90),
        "180" => Ok(Rotation::R180),
        "270" => Ok(Rotation::R270),
        _ => Err("use 0, 90, 180 or 270".into()),
    }
}

fn parse_color(text: &str) -> Result<Color, String> {
    let digits = text.trim_start_matches('#');
    match u32::from_str_radix(digits, 16) {
        Ok(value) if digits.len() == 6 => {
            let [_, r, g, b] = value.to_be_bytes();
            Ok(Color([r, g, b]))
        }
        _ => Err("use six hexadecimal digits, such as 00AACC".into()),
    }
}

impl MediaArgs {
    fn media(&self, quality: u8) -> Media {
        Media {
            path: Some(self.file.clone()),
            render: RenderOptions {
                orientation: self.orientation,
                transform: Transform {
                    scaling: match self.scaling {
                        ScalingArg::Fit => Scaling::Fit,
                        ScalingArg::Fill => Scaling::Fill,
                        ScalingArg::Stretch => Scaling::Stretch,
                        ScalingArg::CenterCrop => Scaling::CenterCrop,
                        ScalingArg::Manual => Scaling::Manual {
                            scale: self.zoom,
                            x: self.x,
                            y: self.y,
                        },
                    },
                    align_x: self.align_x,
                    align_y: self.align_y,
                    rotation: self.rotate,
                    flip_horizontal: self.flip_horizontal,
                    flip_vertical: self.flip_vertical,
                    background: self.background.0,
                },
                quality,
                cache_bytes: self.cache_mb.saturating_mul(1024 * 1024),
            },
            looping: !self.once,
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    // Finish the current frame on Ctrl+C rather than leaving it half sent.
    ctrlc::set_handler(move || flag.store(true, Ordering::Relaxed))?;

    match cli.command {
        Cmd::Devices => list_devices(),
        Cmd::Report { entry } => report(entry),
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
        Cmd::Play {
            target,
            stream,
            media,
            seconds,
        } => play(&target, stream, &media, Duration::from_secs(seconds), &stop),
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

/// Plays through the same workers the desktop application will use.
fn play(
    target: &Target,
    stream: Stream,
    args: &MediaArgs,
    duration: Duration,
    stop: &AtomicBool,
) -> Result<()> {
    let sensors = Arc::new(Sensors::start()?);
    let mut players = Vec::new();
    for (id, lcd) in connect(target)? {
        prepare(&lcd, stream).with_context(|| id.clone())?;
        let player = Player::spawn(Box::new(lcd), args.max_fps, sensors.clone())?;
        player.set_speed(args.speed);
        player.play(args.media(stream.quality));
        players.push((id, player));
    }
    let (cpu, started) = (system::cpu_time(), Instant::now());
    while started.elapsed() < duration && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let elapsed = started.elapsed().as_secs_f64();
    let busy = (system::cpu_time() - cpu).as_secs_f64() / elapsed;
    let memory = system::working_set() as f64 / 1e6;
    let mut errors = Vec::new();
    for (id, player) in &players {
        let s = player.status();
        println!(
            "{id}: sent {} ({:.2} FPS), skipped {}, unanswered {}, cache {:.1} MB{}",
            s.sent,
            s.sent as f64 / elapsed,
            s.skipped,
            s.unanswered,
            s.cached_bytes as f64 / 1e6,
            if s.fully_cached {
                ""
            } else {
                " (not fully cached)"
            },
        );
        for error in [s.device_error, s.media_error].into_iter().flatten() {
            errors.push(format!("{id}: {error}"));
        }
    }
    println!(
        "process: {:.2}% of one core, working set {memory:.1} MB",
        busy * 100.0
    );
    if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(errors.join("\n")))
    }
}

/// `264A:233C` -> the two numbers.
fn usb_id(text: &str) -> Result<(u16, u16), String> {
    let number = |part: &str| u16::from_str_radix(part, 16).ok();
    text.split_once(':')
        .and_then(|(vendor, product)| Some((number(vendor)?, number(product)?)))
        .ok_or_else(|| "expected an ID like 264A:233C".into())
}

fn report(entry: Option<(u16, u16)>) -> Result<()> {
    let entries = survey()?;
    if let Some(id) = entry {
        let own: Vec<_> = entries
            .into_iter()
            .filter(|e| (e.vendor_id, e.product_id) == id)
            .collect();
        let device =
            catalog::template(&own).context("no such device; run `report` without --entry")?;
        println!("{}", serde_json::to_string_pretty(&device)?);
        return Ok(());
    }
    println!(
        "Report for a display request, omni-lcd-cli {}",
        env!("CARGO_PKG_VERSION")
    );
    let mut last = None;
    for e in &entries {
        let device = (e.vendor_id, e.product_id);
        if last.replace(device) != Some(device) {
            println!(
                "\n{:04X}:{:04X}  {} / {}",
                e.vendor_id, e.product_id, e.manufacturer, e.product
            );
            if let Some(known) = catalog::find(e.vendor_id, e.product_id) {
                println!("  in the device list: {}, {:?}", known.name, known.status);
            }
        }
        let reports = e
            .reports
            .map_or("unknown".into(), |(input, output, feature)| {
                format!("input {input} B, output {output} B, feature {feature} B")
            });
        println!(
            "  interface {}, usage {:04X}:{:04X}, {reports}",
            e.interface, e.usage_page, e.usage
        );
    }
    if entries.is_empty() {
        println!("\nNo HID device with its own protocol was found.");
    }
    Ok(())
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
    let frame = EncodedFrame { jpeg: jpeg.into() };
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
