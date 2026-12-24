use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error)]
#[error("Display does not support VCP 0x{0:02X}.")]
pub struct Unsupported(pub u8);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct VcpValue {
    pub current: u16,
    pub maximum: u16,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub model: String,
    pub serial: String,
    pub connected: bool,
}

pub fn edid(bytes: &[u8]) -> Result<Option<Identity>> {
    ensure!(bytes.len() >= 128, "Truncated EDID");
    ensure!(
        bytes[..8] == [0, 255, 255, 255, 255, 255, 255, 0],
        "Invalid EDID header"
    );
    ensure!(
        bytes[..128].iter().fold(0u8, |s, b| s.wrapping_add(*b)) == 0,
        "Invalid EDID checksum"
    );
    if u16::from_be_bytes([bytes[8], bytes[9]]) != 0x10ac {
        return Ok(None);
    }
    let mut model = String::new();
    let mut serial = String::new();
    for descriptor in bytes[54..126].as_chunks::<18>().0 {
        if descriptor[..3] != [0, 0, 0] || ![0xfc, 0xff].contains(&descriptor[3]) {
            continue;
        }
        let text = std::str::from_utf8(&descriptor[5..18])
            .context("Non-ASCII EDID descriptor")?
            .trim_matches(|c: char| c.is_whitespace() || c.is_control())
            .to_owned();
        match descriptor[3] {
            0xfc => model = text,
            0xff => serial = text,
            _ => {}
        }
    }
    if model.is_empty() {
        model = format!("DEL-{:04X}", u16::from_le_bytes([bytes[10], bytes[11]]));
    }
    if serial.is_empty() {
        serial = format!("{:08X}", u32::from_le_bytes(bytes[12..16].try_into()?));
    }
    Ok(Some(Identity {
        id: format!("{model}:{serial}"),
        model,
        serial,
        connected: true,
    }))
}

pub fn request(payload: &[u8]) -> Vec<u8> {
    assert!(payload.len() < 128);
    let mut bytes = vec![0x80 | payload.len() as u8];
    bytes.extend_from_slice(payload);
    bytes.push(bytes.iter().fold(0x3f, |a, b| a ^ b));
    bytes
}

pub fn reply(bytes: &[u8]) -> Result<&[u8]> {
    ensure!(
        bytes.len() >= 3 && bytes[0] == 0x6e && bytes[1] & 0x80 != 0,
        "Invalid DDC header"
    );
    let len = (bytes[1] & 0x7f) as usize;
    ensure!(len + 3 <= bytes.len(), "Truncated DDC reply");
    ensure!(
        bytes[..len + 3].iter().fold(0x50, |a, b| a ^ b) == 0,
        "DDC checksum mismatch"
    );
    Ok(&bytes[2..2 + len])
}

pub fn vcp_reply(bytes: &[u8], code: u8) -> Result<VcpValue> {
    let p = reply(bytes)?;
    ensure!(
        p.len() == 8 && p[0] == 2 && p[2] == code,
        "Unexpected VCP reply; another controller may be using DDC"
    );
    if p[1] == 1 {
        return Err(Unsupported(code).into());
    }
    ensure!(p[1] == 0, "VCP error result {}", p[1]);
    Ok(VcpValue {
        maximum: u16::from_be_bytes([p[4], p[5]]),
        current: u16::from_be_bytes([p[6], p[7]]),
    })
}

#[derive(Debug, Clone)]
pub struct Capabilities {
    pub features: BTreeMap<u8, Vec<u16>>,
}
impl Capabilities {
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(
            !text.is_empty() && text.len() < 8192 && text.is_ascii(),
            "Invalid capability string"
        );
        let mut depth = 0usize;
        for byte in text.bytes() {
            if byte == b'(' {
                depth += 1;
            }
            if byte == b')' {
                depth = depth.checked_sub(1).context("Unbalanced capabilities")?;
            }
        }
        ensure!(depth == 0, "Truncated capabilities");
        let spaced = text.replace('(', " ( ").replace(')', " ) ");
        let tokens: Vec<_> = spaced.split_whitespace().collect();
        let mut i = tokens
            .iter()
            .position(|t| t.eq_ignore_ascii_case("vcp"))
            .context("Capabilities contain no VCP section")?
            + 1;
        ensure!(
            tokens.get(i) == Some(&"("),
            "Missing VCP opening parenthesis"
        );
        i += 1;
        let mut features = BTreeMap::new();
        while let Some(token) = tokens.get(i) {
            if *token == ")" {
                return Ok(Self { features });
            }
            let code = u8::from_str_radix(token, 16).context("Invalid VCP code")?;
            i += 1;
            let mut values = vec![];
            if tokens.get(i) == Some(&"(") {
                i += 1;
                while tokens.get(i) != Some(&")") {
                    let token = tokens.get(i).context("Unclosed VCP values")?;
                    values.push(u16::from_str_radix(token, 16).context("Invalid VCP value")?);
                    i += 1;
                }
                i += 1;
            }
            ensure!(
                features.insert(code, values).is_none(),
                "Duplicate VCP code"
            );
        }
        bail!("Unclosed VCP section")
    }
    pub fn auto_brightness(&self, model: &str) -> bool {
        model.trim_start_matches("DELL ") == "U5226KW"
            || self.features.get(&0x66).is_some_and(|v| {
                v.iter()
                    .any(|v| [0x0f02, 0x0d02, 0x0102, 0x00f2, 0x00d2].contains(v))
            })
    }
    pub fn input(&self, input: u16) -> Result<()> {
        ensure!(
            self.features.get(&0x60).is_some_and(|v| v.contains(&input)),
            "Input {} is not advertised by this monitor",
            input_name(input)
        );
        Ok(())
    }
}

pub fn auto_state(value: u16) -> Option<bool> {
    if value & 2 != 0 {
        Some(true)
    } else if value & 1 != 0 {
        Some(false)
    } else {
        None
    }
}
pub fn auto_value(value: u16, enabled: bool) -> u16 {
    (value & 0xfffc) | if enabled { 2 } else { 1 }
}

pub fn absolute(percent: u8, maximum: u16) -> Result<u16> {
    ensure!(
        percent <= 100 && maximum > 0,
        "Invalid percentage or zero display maximum"
    );
    Ok(((maximum as u32 * percent as u32 + 50) / 100) as u16)
}
pub fn relative(value: VcpValue, delta: i16) -> Result<u16> {
    ensure!(
        (-100..=100).contains(&delta) && delta != 0,
        "Step must be 1...100 percentage points"
    );
    ensure!(
        value.maximum > 0 && value.current <= value.maximum,
        "Invalid display level range"
    );
    let step = ((value.maximum as i32 * delta.unsigned_abs() as i32 + 50) / 100).max(1);
    Ok((value.current as i32 + step * delta.signum() as i32).clamp(0, value.maximum as i32) as u16)
}

const INPUTS: &[(u16, &str)] = &[
    (1, "vga"),
    (3, "dvi1"),
    (4, "dvi2"),
    (0x0f, "dp1"),
    (0x10, "dp2"),
    (0x11, "hdmi1"),
    (0x12, "hdmi2"),
    (0x19, "thunderbolt"),
    (0x1b, "usbc"),
];
pub fn input_name(value: u16) -> String {
    INPUTS
        .iter()
        .find(|(v, _)| *v == value)
        .map(|(_, n)| n.to_string())
        .unwrap_or_else(|| format!("0x{value:02X}"))
}
pub fn input_value(text: &str) -> Result<u16> {
    let text = text.to_ascii_lowercase();
    if let Some((v, _)) = INPUTS.iter().find(|(_, n)| *n == text) {
        return Ok(*v);
    }
    if let Some(hex) = text.strip_prefix("0x") {
        return Ok(u16::from_str_radix(hex, 16)?);
    }
    bail!("Unknown input '{text}'; use inputs to list supported names")
}
