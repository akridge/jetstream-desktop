//! Site metadata for the map: a CSV/TSV, a JSON list or a GeoJSON file with a site key and a
//! latitude and longitude for each site, linked to images by their catalog group, folder, file
//! name, a regex, or a field on the label record.

use std::collections::HashMap;

use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{basename, Review, Site};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SiteLink {
    /// Whichever of the others links the most images.
    #[default]
    Auto,
    /// The image's catalog group (or folder).
    Group,
    /// A folder in the image's path (0: the first).
    Folder { index: usize },
    /// A part of the file name split at _ - . and spaces.
    Name,
    /// A regex on the file name; the capture group is the site key.
    Regex { pattern: String, group: usize },
    /// A `site`/`site_id`/`station` field on the label record.
    Field,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SitesSpec {
    /// Local path or gs:// URI.
    pub path: String,
    /// Column names (detected when empty).
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub lat: Option<String>,
    #[serde(default)]
    pub lon: Option<String>,
    #[serde(default)]
    pub link: SiteLink,
}

/// A table of text cells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// CSV with quotes ("" escapes, line breaks inside quotes).
pub fn parse_csv(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c if c == delimiter => row.push(std::mem::take(&mut field)),
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|f| !f.trim().is_empty()));
    rows
}

fn cell(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Read a sites file into a table (GeoJSON points become `latitude`/`longitude` columns).
pub fn read_table(bytes: &[u8], name: &str) -> Result<Table> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".csv") || lower.ends_with(".tsv") || lower.ends_with(".txt") {
        let first = text.lines().next().unwrap_or("");
        let delimiter = [',', '\t', ';', '|'].into_iter().max_by_key(|d| first.matches(*d).count()).unwrap_or(',');
        let mut rows = parse_csv(text, delimiter);
        if rows.is_empty() {
            bail!("{name} is empty");
        }
        let headers = rows.remove(0).into_iter().map(|h| h.trim().to_string()).collect();
        return Ok(Table { headers, rows });
    }
    let value: Value = serde_json::from_str(text).with_context(|| format!("{name} isn't CSV or JSON"))?;
    let features = value.get("features").and_then(Value::as_array);
    let items: Vec<serde_json::Map<String, Value>> = if let Some(features) = features {
        features
            .iter()
            .filter_map(|f| {
                let mut props = f.get("properties").and_then(Value::as_object).cloned().unwrap_or_default();
                let coords = f.get("geometry").filter(|g| g.get("type").and_then(Value::as_str) == Some("Point")).and_then(|g| g.get("coordinates")).and_then(Value::as_array)?;
                props.insert("longitude".into(), coords.first()?.clone());
                props.insert("latitude".into(), coords.get(1)?.clone());
                Some(props)
            })
            .collect()
    } else {
        let list = value.as_array().or_else(|| value.get("sites").and_then(Value::as_array)).context("Expected a list of sites")?;
        list.iter().filter_map(|v| v.as_object().cloned()).collect()
    };
    let mut headers: Vec<String> = Vec::new();
    for item in &items {
        for k in item.keys() {
            if !headers.contains(k) {
                headers.push(k.clone());
            }
        }
    }
    let rows = items.iter().map(|item| headers.iter().map(|h| item.get(h).map(cell).unwrap_or_default()).collect()).collect();
    Ok(Table { headers, rows })
}

fn find_column(headers: &[String], names: &[&str]) -> Option<String> {
    for n in names {
        if let Some(h) = headers.iter().find(|h| h.trim().eq_ignore_ascii_case(n)) {
            return Some(h.clone());
        }
    }
    None
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Columns {
    pub key: Option<String>,
    pub lat: Option<String>,
    pub lon: Option<String>,
    pub headers: Vec<String>,
}

pub fn detect_columns(table: &Table) -> Columns {
    let h = &table.headers;
    Columns {
        key: find_column(h, &["site", "site_id", "siteid", "site_name", "station", "station_id", "name", "id", "key", "group"]),
        lat: find_column(h, &["lat", "latitude", "decimallatitude", "lat_dd", "y"]),
        lon: find_column(h, &["lon", "lng", "long", "longitude", "decimallongitude", "lon_dd", "x"]),
        headers: h.clone(),
    }
}

/// Decimal degrees from "19.5", "-155.9", "19.5N" or "155.9 W".
fn degrees(text: &str) -> Option<f64> {
    let t = text.trim();
    let (num, sign) = match t.chars().last()? {
        'S' | 's' | 'W' | 'w' => (&t[..t.len() - 1], -1.0),
        'N' | 'n' | 'E' | 'e' => (&t[..t.len() - 1], 1.0),
        _ => (t, 1.0),
    };
    num.trim().trim_end_matches('°').parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * sign)
}

/// Sites from a table; rows without a usable location are counted in the warnings. Swapped
/// latitude and longitude (|lat| > 90 but |lon| ≤ 90) are put right.
pub fn sites_from(table: &Table, spec: &SitesSpec) -> Result<(Vec<Site>, Vec<String>)> {
    let found = detect_columns(table);
    let key = spec.key.clone().filter(|k| !k.is_empty()).or(found.key).context("Couldn't tell which column names the site")?;
    let lat = spec.lat.clone().filter(|k| !k.is_empty()).or(found.lat).context("Couldn't find a latitude column")?;
    let lon = spec.lon.clone().filter(|k| !k.is_empty()).or(found.lon).context("Couldn't find a longitude column")?;
    let col = |name: &str| table.headers.iter().position(|h| h == name).with_context(|| format!("No column named {name}"));
    let (ki, lai, loi) = (col(&key)?, col(&lat)?, col(&lon)?);
    let mut sites = Vec::new();
    let (mut no_place, mut swapped) = (0, 0);
    for row in &table.rows {
        let get = |i: usize| row.get(i).map(String::as_str).unwrap_or("");
        let (Some(mut la), Some(mut lo)) = (degrees(get(lai)), degrees(get(loi))) else {
            no_place += 1;
            continue;
        };
        if la.abs() > 90.0 && lo.abs() <= 90.0 {
            std::mem::swap(&mut la, &mut lo);
            swapped += 1;
        }
        if la.abs() > 90.0 || lo.abs() > 180.0 {
            no_place += 1;
            continue;
        }
        let k = get(ki).trim().to_string();
        if k.is_empty() {
            continue;
        }
        let props = table.headers.iter().enumerate().filter(|(i, _)| ![ki, lai, loi].contains(i)).take(12).map(|(i, h)| (h.clone(), get(i).to_string())).filter(|(_, v)| !v.is_empty()).collect();
        sites.push(Site { name: k.clone(), key: k, lat: la, lon: lo, props });
    }
    let mut warnings = Vec::new();
    if no_place > 0 {
        warnings.push(format!("{no_place} sites have no usable latitude and longitude."));
    }
    if swapped > 0 {
        warnings.push(format!("{swapped} sites had latitude and longitude swapped; they were put right."));
    }
    Ok((sites, warnings))
}

fn name_tokens(name: &str) -> impl Iterator<Item = &str> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty())
}

/// The site key an image would have under `link` (lowercased for matching).
fn key_for(review: &Review, i: usize, link: &SiteLink, re: Option<&Regex>, keys: &HashMap<String, u32>) -> Option<u32> {
    let img = &review.images[i];
    let path = img.object.as_ref().map(|o| o.path.as_str()).unwrap_or(&img.key);
    let lookup = |k: &str| keys.get(&k.trim().to_lowercase()).copied();
    match link {
        SiteLink::Auto => None,
        SiteLink::Group => img.group.as_deref().and_then(lookup),
        SiteLink::Field => img.site_field.as_deref().and_then(lookup),
        SiteLink::Folder { index } => {
            let segs: Vec<&str> = path.split('/').collect();
            segs.get(..segs.len().saturating_sub(1)).and_then(|d| d.get(*index)).and_then(|s| lookup(s))
        }
        SiteLink::Name => {
            let base = basename(path);
            // Whole name parts, then runs of parts (keys like "HAW_2019_001").
            let parts: Vec<&str> = name_tokens(base).collect();
            for n in (1..=parts.len().min(4)).rev() {
                for w in parts.windows(n) {
                    for sep in ["_", "-", ""] {
                        if let Some(s) = lookup(&w.join(sep)) {
                            return Some(s);
                        }
                    }
                }
            }
            None
        }
        SiteLink::Regex { group, .. } => re.and_then(|re| re.captures(basename(path))).and_then(|c| c.get(*group).or_else(|| c.get(0))).and_then(|m| lookup(m.as_str())),
    }
}

/// Link images to sites; returns the link used and how many images it linked.
pub fn link(review: &mut Review, link: &SiteLink) -> (SiteLink, usize) {
    let keys: HashMap<String, u32> = review.sites.iter().enumerate().map(|(i, s)| (s.key.trim().to_lowercase(), i as u32)).collect();
    let re = match link {
        SiteLink::Regex { pattern, .. } => crate::catalog::user_regex(pattern),
        _ => None,
    };
    let try_link = |review: &Review, l: &SiteLink| -> Vec<Option<u32>> { (0..review.images.len()).map(|i| key_for(review, i, l, re.as_ref(), &keys)).collect() };
    let (chosen, found) = match link {
        SiteLink::Auto => {
            let candidates = [SiteLink::Field, SiteLink::Group, SiteLink::Name, SiteLink::Folder { index: 0 }, SiteLink::Folder { index: 1 }, SiteLink::Folder { index: 2 }];
            candidates
                .into_iter()
                .map(|l| {
                    let f = try_link(review, &l);
                    (l, f)
                })
                .max_by_key(|(_, f)| f.iter().filter(|s| s.is_some()).count())
                .unwrap_or((SiteLink::Group, vec![None; review.images.len()]))
        }
        other => (other.clone(), try_link(review, other)),
    };
    let n = found.iter().filter(|s| s.is_some()).count();
    for (img, site) in review.images.iter_mut().zip(found) {
        img.site = site;
    }
    (chosen, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_csv_and_fixes_swapped() {
        let t = read_table(b"Site,Latitude,Longitude,Depth\nKON_01,19.6,-155.99,12\n\"HIL, 2\",-155.1,19.7,8\nbad,,\n", "s.csv").unwrap();
        let c = detect_columns(&t);
        assert_eq!((c.key.as_deref(), c.lat.as_deref(), c.lon.as_deref()), (Some("Site"), Some("Latitude"), Some("Longitude")));
        let (sites, warnings) = sites_from(&t, &SitesSpec::default()).unwrap();
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[1].key, "HIL, 2");
        assert!((sites[1].lat - 19.7).abs() < 1e-9 && (sites[1].lon + 155.1).abs() < 1e-9);
        assert_eq!(sites[0].props, vec![("Depth".to_string(), "12".to_string())]);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn reads_geojson() {
        let t = read_table(br#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[-155.9,19.5]},"properties":{"station":"S1"}}]}"#, "x.geojson").unwrap();
        let (sites, _) = sites_from(&t, &SitesSpec::default()).unwrap();
        assert_eq!(sites[0].key, "S1");
        assert_eq!((sites[0].lat, sites[0].lon), (19.5, -155.9));
    }

    #[test]
    fn degrees_with_hemispheres() {
        assert_eq!(degrees("19.5N"), Some(19.5));
        assert_eq!(degrees("155.5 W"), Some(-155.5));
        assert_eq!(degrees("x"), None);
    }
}
