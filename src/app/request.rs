//! Helps people to ask for support of their display. Nothing is sent from here: the
//! browser opens the form of the project with the data filled in.

use omni_lcd::devices::catalog::{self, Device, Status};
use omni_lcd::devices::discovery;
use serde::Deserialize;
use serde_json::{Value, json};

const FORM: &str = "https://github.com/spasimirkirov/omni-lcd-controller/issues/new";
/// Windows does not reliably open longer addresses.
const MAX_ADDRESS: usize = 2000;

/// Connected devices that could be an unsupported display, as entries for the
/// device list, and the categories to choose from. Sends nothing to the devices.
pub fn candidates() -> Result<Value, String> {
    let entries = discovery::survey().map_err(|e| format!("Cannot list the devices: {e}"))?;
    let supported = |d: &Device| {
        catalog()
            .iter()
            .any(|known| known.status == Status::Supported && known.usb_id() == d.usb_id())
    };
    let devices: Vec<_> = entries
        .chunk_by(|a, b| (a.vendor_id, a.product_id) == (b.vendor_id, b.product_id))
        .filter_map(catalog::template)
        .filter(|d| !supported(d))
        .collect();
    let categories = catalog::catalog().categories.iter();
    let categories: Vec<_> = categories.map(|c| json!([c.id, c.name])).collect();
    Ok(json!({"devices": devices, "categories": categories}))
}

fn catalog() -> &'static [Device] {
    &catalog::catalog().devices
}

/// The answers for the form in `.github/ISSUE_TEMPLATE/display-request.yml`.
#[derive(Debug, Deserialize)]
pub struct Answers {
    product: String,
    usb: String,
    report: String,
    screen: String,
    program: String,
    testing: bool,
}

/// The address of the form, and whether the report fitted into it.
pub fn address(answers: &Answers) -> (String, bool) {
    let title = format!("Display: {}", answers.product);
    let mut fields = vec![
        ("template", "display-request.yml"),
        ("title", &title),
        ("product", &answers.product),
        ("usb", &answers.usb),
        ("screen", &answers.screen),
        ("program", &answers.program),
        ("testing", if answers.testing { "Yes" } else { "No" }),
        ("report", &answers.report),
    ];
    fields.retain(|(_, value)| !value.is_empty());
    let build = |fields: &[(&str, &str)]| {
        tauri::Url::parse_with_params(FORM, fields).map_or_else(|_| FORM.into(), String::from)
    };
    let full = build(&fields);
    if full.len() <= MAX_ADDRESS {
        return (full, true);
    }
    fields.retain(|(name, _)| *name != "report");
    (build(&fields), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answers(report: &str) -> Answers {
        serde_json::from_value(json!({
            "product": "Cooler & Co <1>", "usb": "1234:00AB", "report": report,
            "screen": "480x480, round", "program": "", "testing": true,
        }))
        .unwrap()
    }

    #[test]
    fn answers_become_an_address() {
        let (address, complete) = address(&answers("{\"id\":\"a&b\"}"));
        assert!(complete);
        assert!(address.starts_with(&format!("{FORM}?template=display-request.yml&")));
        assert!(address.contains("&product=Cooler+%26+Co+%3C1%3E&usb=1234%3A00AB&"));
        assert!(address.ends_with("&testing=Yes&report=%7B%22id%22%3A%22a%26b%22%7D"));
        assert!(!address.contains("program="));
    }

    #[test]
    fn a_long_report_is_left_out() {
        let (address, complete) = address(&answers(&"\"".repeat(1000)));
        assert!(!complete && address.len() <= MAX_ADDRESS && !address.contains("report="));
    }

    #[test]
    fn the_form_has_these_fields() {
        let form = include_str!("../../.github/ISSUE_TEMPLATE/display-request.yml");
        for id in ["product", "usb", "screen", "program", "testing", "report"] {
            assert!(form.contains(&format!("    id: {id}\n")), "{id}");
        }
        assert!(form.contains(r#"options: ["Yes", "No"]"#));
    }
}
