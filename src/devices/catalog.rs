//! The list of known displays in `devices/devices.json`. It informs people and tools
//! only: an entry never makes Omni LCD send anything. That needs a driver, and a test
//! keeps both in agreement.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use super::discovery::SurveyEntry;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(rename = "$schema")]
    pub schema: String,
    pub version: u32,
    pub categories: Vec<Category>,
    pub devices: Vec<Device>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub description: String,
}

/// `None` means unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub brand: Option<String>,
    pub category: String,
    pub status: Status,
    pub usb: Usb,
    pub screen: Screen,
    pub interfaces: Vec<Interface>,
    pub features: Features,
    pub picture: Picture,
    pub measured_fps: MeasuredFps,
    pub official_software: Option<String>,
    pub protocol: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Works in Omni LCD.
    Supported,
    /// The protocol is understood, but there is no driver.
    Known,
    /// Someone described the display and asked for support.
    Requested,
}

impl Device {
    /// `264A:233C`
    pub fn usb_id(&self) -> String {
        format!("{}:{}", self.usb.vendor_id, self.usb.product_id)
    }
}

/// IDs are four hexadecimal digits in capitals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usb {
    pub vendor_id: String,
    pub product_id: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub shape: Option<Shape>,
    pub diagonal_inches: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Circle,
    Rectangle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub number: i32,
    pub usage_page: String,
    pub usage: String,
    pub input: Option<u16>,
    pub output: Option<u16>,
    pub feature: Option<u16>,
    pub role: Option<Role>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Control,
    Frames,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    pub brightness: Option<bool>,
    pub coolant_temperature: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    pub format: Option<Format>,
    pub chroma: Option<String>,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Jpeg,
    Rgb565,
    Rgb888,
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredFps {
    pub simple: Option<f64>,
    pub detailed: Option<f64>,
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../devices/devices.json"))
            .expect("a test checks this file")
    })
}

fn hex(number: u16) -> String {
    format!("{number:04X}")
}

pub fn find(vendor_id: u16, product_id: u16) -> Option<&'static Device> {
    let ids = (hex(vendor_id), hex(product_id));
    let same = |d: &&Device| (&d.usb.vendor_id, &d.usb.product_id) == (&ids.0, &ids.1);
    catalog().devices.iter().find(same)
}

/// An entry with everything Windows knows; people fill in the rest. `entries` are the
/// interfaces of one device.
pub fn template(entries: &[SurveyEntry]) -> Option<Device> {
    let first = entries.first()?;
    let known = |text: &str| Some(text.to_owned()).filter(|t| !t.is_empty());
    Some(Device {
        id: format!("brand-{:04x}", first.product_id),
        name: first.product.clone(),
        brand: None,
        category: "other".into(),
        status: Status::Requested,
        usb: Usb {
            vendor_id: hex(first.vendor_id),
            product_id: hex(first.product_id),
            manufacturer: known(&first.manufacturer),
            product: known(&first.product),
        },
        screen: Screen::default(),
        interfaces: entries
            .iter()
            .map(|e| Interface {
                number: e.interface,
                usage_page: hex(e.usage_page),
                usage: hex(e.usage),
                input: e.reports.map(|r| r.0),
                output: e.reports.map(|r| r.1),
                feature: e.reports.map(|r| r.2),
                role: None,
            })
            .collect(),
        features: Features::default(),
        picture: Picture::default(),
        measured_fps: MeasuredFps::default(),
        official_software: None,
        protocol: None,
        notes: None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::devices::DisplayShape;
    use crate::devices::thermaltake::{PROFILES, VENDOR_ID};

    #[test]
    fn entries_are_complete_and_unique() {
        let Catalog {
            version,
            categories,
            devices,
            ..
        } = catalog();
        assert_eq!(*version, 1);
        let known: HashSet<_> = categories.iter().map(|c| &c.id).collect();
        assert_eq!(known.len(), categories.len());
        let mut ids = HashSet::new();
        let mut usb = HashSet::new();
        for d in devices {
            assert!(ids.insert(&d.id), "{} exists twice", d.id);
            assert!(
                usb.insert((&d.usb.vendor_id, &d.usb.product_id)),
                "{}",
                d.id
            );
            assert!(known.contains(&d.category), "{}: {}", d.id, d.category);
            let numbers = [&d.usb.vendor_id, &d.usb.product_id];
            let pages = d.interfaces.iter().flat_map(|i| [&i.usage_page, &i.usage]);
            for id in numbers.into_iter().chain(pages) {
                let number = u16::from_str_radix(id, 16).unwrap();
                assert_eq!(*id, hex(number), "{}", d.id);
            }
            if let Some(path) = d.protocol.as_ref().filter(|p| !p.starts_with("https://")) {
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
                assert!(root.join(path).is_file(), "{path}");
            }
        }
    }

    #[test]
    fn supported_entries_match_the_drivers() {
        let supported = catalog().devices.iter();
        let supported = supported.filter(|d| d.status == Status::Supported);
        assert_eq!(supported.count(), PROFILES.len());
        for profile in PROFILES {
            let device = find(VENDOR_ID, profile.product_id).unwrap();
            let caps = profile.capabilities;
            assert_eq!(device.status, Status::Supported);
            assert_eq!(device.name, profile.name);
            assert_eq!(device.category, serde_json::to_value(profile.kind).unwrap());
            assert_eq!(device.screen.width, Some(caps.width));
            assert_eq!(device.screen.height, Some(caps.height));
            let circle = caps.shape == DisplayShape::Circle;
            assert_eq!(device.screen.shape == Some(Shape::Circle), circle);
            assert_eq!(device.features.brightness, Some(caps.brightness));
            assert_eq!(device.features.coolant_temperature, Some(caps.coolant));
            assert_eq!(device.picture.max_bytes, Some(caps.max_frame_bytes));
        }
    }

    #[test]
    fn a_template_is_a_valid_entry() {
        let entry = SurveyEntry {
            vendor_id: 0x1234,
            product_id: 0xAB,
            interface: 1,
            usage_page: 0xFF00,
            usage: 1,
            manufacturer: String::new(),
            product: "Screen".into(),
            reports: Some((65, 1025, 0)),
        };
        let device = template(&[entry]).unwrap();
        assert_eq!(device.usb.product_id, "00AB");
        assert_eq!(device.usb.manufacturer, None);
        let text = serde_json::to_string(&device).unwrap();
        assert_eq!(serde_json::from_str::<Device>(&text).unwrap(), device);
        assert!(template(&[]).is_none());
    }
}
