//! Calibrated 2D measurements in PDF user space (ISO 32000-2 §12.9, measurement properties).
//! Viewports and annotations carry standard rectilinear /Measure dictionaries; the
//! annotations use the measurement intents of line, polygon and polyline annotations (§12.5.6).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod classifications;
pub mod hvac;
pub mod presets;
pub mod review_metadata;
pub mod review_status;
pub mod snap;
#[cfg(not(target_arch = "wasm32"))]
pub mod xlsx;

use serde::{Deserialize, Serialize};
use simplypdf_annot::{Meta, NewAnnotation, Shape, Style};
use simplypdf_cos::{Dict, Document, ObjRef, Object, PdfString};

pub type Point = [f64; 2];
pub const MAX_POINTS: usize = 2048;
const MAX_COORD: f64 = 1e9;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MeasureError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Annotation(#[from] simplypdf_annot::AnnotError),
}
type Result<T> = std::result::Result<T, MeasureError>;
fn invalid(s: &str) -> MeasureError {
    MeasureError::Invalid(s.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Distance,
    Perimeter,
    Area,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Distance => "distance",
            Self::Perimeter => "perimeter",
            Self::Area => "area",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "distance" => Some(Self::Distance),
            "perimeter" => Some(Self::Perimeter),
            "area" => Some(Self::Area),
            _ => None,
        }
    }
    fn intent(self) -> &'static str {
        match self {
            Self::Distance => "LineDimension",
            Self::Perimeter => "PolyLineDimension",
            Self::Area => "PolygonDimension",
        }
    }
}

/// Conversion from PDF user units to real-world units. Y can use a different scale.
/// Distance and area conversion factors are relative to X (the rectilinear measure
/// dictionary, ISO 32000-2 §12.9).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scale {
    pub x: f64,
    pub y: f64,
    pub unit: String,
    pub distance_factor: f64,
    pub area_factor: f64,
    pub area_unit: String,
    pub precision: u8,
    pub ratio: String,
}
impl Default for Scale {
    fn default() -> Self {
        Self {
            x: 1.0 / 72.0,
            y: 1.0 / 72.0,
            unit: "in".into(),
            distance_factor: 1.0,
            area_factor: 1.0,
            area_unit: "in^2".into(),
            precision: 2,
            ratio: "1 in = 1 in".into(),
        }
    }
}
impl Scale {
    pub fn new(units_per_user_unit: f64, unit: &str, precision: u8) -> Result<Self> {
        let out = Self {
            x: units_per_user_unit,
            y: units_per_user_unit,
            unit: unit.into(),
            distance_factor: 1.0,
            area_factor: 1.0,
            area_unit: format!("{unit}^2"),
            precision,
            ratio: format!("1 pt = {units_per_user_unit} {unit}"),
        };
        out.validate()?;
        Ok(out)
    }
    pub fn calibrate(a: Point, b: Point, real_distance: f64, unit: &str, precision: u8) -> Result<Self> {
        check_points(&[a, b])?;
        if !real_distance.is_finite() || real_distance <= 0.0 {
            return Err(invalid("calibration distance must be finite and positive"));
        }
        let length = distance(a, b);
        if length < 1e-6 {
            return Err(invalid("calibration needs two distinct points"));
        }
        Self::new(real_distance / length, unit, precision)
    }
    /// A scale as a plan writes it: `page` `page_unit` on the page is `real` `unit` in the real
    /// world ("1 mm = 50 mm" at 1:50). `a` and `b` are the user-space ends of one display point,
    /// as for [`Scale::calibrate`]. The page side is converted to points, so the stored factors
    /// stay per user-space unit; the ratio string keeps the units as entered.
    pub fn ratio(a: Point, b: Point, page: f64, page_unit: PageUnit, real: f64, unit: &str, precision: u8) -> Result<Self> {
        if !page.is_finite() || page <= 0.0 || !real.is_finite() || real <= 0.0 {
            return Err(invalid("both sides of a scale ratio must be finite and positive"));
        }
        let page_points = page * page_unit.points();
        if !page_points.is_finite() || page_points <= 0.0 {
            return Err(invalid("page distance exceeds the supported scale range"));
        }
        let real_per_point = real / page_points;
        if !real_per_point.is_finite() || real_per_point <= 0.0 {
            return Err(invalid("scale ratio is too small or large to represent"));
        }
        let mut out = Self::calibrate(a, b, real_per_point, unit, precision)?;
        out.ratio = format!("{} {} = {} {unit}", ratio_number(page), page_unit.label(), ratio_number(real));
        out.validate()?;
        Ok(out)
    }
    /// Correct the vertical display scale relative to the horizontal scale. The two points
    /// are the user-space ends of a horizontal display segment, so rotation selects the axis.
    pub fn with_vertical_multiplier(mut self, a: Point, b: Point, multiplier: f64) -> Result<Self> {
        check_points(&[a, b])?;
        self.validate()?;
        if !multiplier.is_finite() || multiplier <= 0.0 {
            return Err(invalid("vertical scale multiplier must be finite and positive"));
        }
        if multiplier == 1.0 {
            return Ok(self);
        }
        if (b[0] - a[0]).abs() > (b[1] - a[1]).abs() {
            self.y *= multiplier;
        } else {
            self.x *= multiplier;
        }
        self.ratio.push_str(&format!(" (vertical × {})", ratio_number(multiplier)));
        self.validate()?;
        Ok(self)
    }
    pub fn validate(&self) -> Result<()> {
        for f in [self.x, self.y, self.distance_factor, self.area_factor] {
            if !f.is_finite() || !(1e-12..=1e12).contains(&f) {
                return Err(invalid("scale factors must be finite and between 1e-12 and 1e12"));
            }
        }
        if self.precision > 6 {
            return Err(invalid("precision must be between 0 and 6 decimal places"));
        }
        // Units are text strings, so non-ASCII labels such as "m²" are allowed.
        for s in [&self.unit, &self.area_unit] {
            let n = s.chars().count();
            if s.trim().is_empty() || n > 24 || s.chars().any(char::is_control) {
                return Err(invalid("unit labels must be 1 to 24 printable characters"));
            }
        }
        if self.ratio.len() > 256 || self.ratio.chars().any(char::is_control) {
            return Err(invalid("invalid scale ratio"));
        }
        Ok(())
    }
    pub fn dictionary(&self) -> Result<Dict> {
        self.validate()?;
        let format = |unit: &str, factor: f64| {
            let mut d = Dict::new();
            d.set(b"Type".to_vec(), Object::name("NumberFormat"));
            d.set(b"U".to_vec(), PdfString::text(unit));
            d.set(b"C".to_vec(), Object::Real(factor));
            d.set(b"F".to_vec(), Object::name(if self.precision == 0 { "R" } else { "D" }));
            if self.precision > 0 {
                d.set(b"D".to_vec(), Object::Int(10_i64.pow(u32::from(self.precision))));
            }
            d.set(b"FD".to_vec(), Object::Bool(true));
            d.set(b"SS".to_vec(), PdfString::text(""));
            Object::Array(vec![Object::Dict(d)])
        };
        let mut d = Dict::new();
        d.set(b"Type".to_vec(), Object::name("Measure"));
        d.set(b"Subtype".to_vec(), Object::name("RL"));
        d.set(b"R".to_vec(), PdfString::text(&self.ratio));
        d.set(b"X".to_vec(), format(&self.unit, self.x));
        if self.x != self.y {
            d.set(b"Y".to_vec(), format(&self.unit, self.y));
            d.set(b"CYX".to_vec(), Object::Real(1.0));
        }
        d.set(b"D".to_vec(), format(&self.unit, self.distance_factor));
        d.set(b"A".to_vec(), format(&self.area_unit, self.area_factor));
        Ok(d)
    }
    /// Single-unit decimal scales are editable. Compound/fractional and non-rectilinear
    /// imports are refused explicitly; their dictionaries and appearance remain untouched.
    pub fn read(doc: &Document, object: &Object) -> Result<Self> {
        let o = doc.resolve(object);
        let d = o.as_dict().ok_or_else(|| invalid("invalid measure dictionary"))?;
        if d.name(b"Subtype").is_some_and(|n| n != b"RL") {
            return Err(invalid("only rectilinear measurement scales are supported"));
        }
        let format = |key: &[u8]| -> Result<(String, f64, u8)> {
            let a = doc.resolve(d.get(key).ok_or_else(|| invalid("measurement scale lacks a number format"))?);
            let a = a.as_array().ok_or_else(|| invalid("invalid measurement number format"))?;
            if a.len() != 1 {
                return Err(invalid("compound measurement units are not supported yet"));
            }
            let o = doc.resolve(a.first().ok_or_else(|| invalid("empty number format"))?);
            let f = o.as_dict().ok_or_else(|| invalid("invalid number format dictionary"))?;
            let precision = match f.name(b"F") {
                Some(b"R") => 0,
                None | Some(b"D") => {
                    let denom = f.int(b"D").unwrap_or(100);
                    (0..=6).find(|p| 10_i64.pow(*p) == denom).ok_or_else(|| invalid("unsupported measurement precision"))?
                }
                _ => return Err(invalid("fractional measurement formats are not supported yet")),
            };
            Ok((text(f, b"U"), f.get(b"C").and_then(Object::as_f64).ok_or_else(|| invalid("missing conversion factor"))?, precision as u8))
        };
        let (unit, x, _) = format(b"X")?;
        let y = if d.contains(b"Y") {
            let (y_unit, y, _) = format(b"Y")?;
            if y_unit != unit {
                return Err(invalid("different coordinate axis units are not supported yet"));
            }
            y * d.get(b"CYX").and_then(Object::as_f64).ok_or_else(|| invalid("Y scale requires CYX for lengths and areas"))?
        } else {
            x
        };
        let (distance_unit, distance_factor, precision) = format(b"D")?;
        if unit != distance_unit {
            return Err(invalid("different coordinate and distance units are not supported yet"));
        }
        let (area_unit, area_factor, _) = format(b"A")?;
        let out = Self { x, y, unit, distance_factor, area_factor, area_unit, precision, ratio: text(d, b"R") };
        out.validate()?;
        Ok(out)
    }
}
/// The unit of the page side of a scale ratio. The PDF keeps scales per user-space unit
/// (ISO 32000-2 §12.9), so a ratio given in one of these is converted to points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageUnit {
    Pt,
    In,
    Mm,
    Cm,
}
impl PageUnit {
    pub const ALL: [Self; 4] = [Self::Pt, Self::In, Self::Mm, Self::Cm];
    pub fn label(self) -> &'static str {
        match self {
            Self::Pt => "pt",
            Self::In => "in",
            Self::Mm => "mm",
            Self::Cm => "cm",
        }
    }
    pub fn from_label(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.label() == s.trim())
    }
    /// Points in one of this unit.
    pub fn points(self) -> f64 {
        match self {
            Self::Pt => 1.0,
            Self::In => 72.0,
            Self::Mm => 72.0 / 25.4,
            Self::Cm => 72.0 / 2.54,
        }
    }
}
/// A side of a scale ratio as people write it: at most six decimals, no trailing zeros.
fn ratio_number(v: f64) -> String {
    let fixed = format!("{v:.6}");
    // Format with a dot first, so trimming zeros cannot erase integer digits.
    let (integer, fraction) = fixed.split_once('.').unwrap_or((fixed.as_str(), ""));
    let trimmed = fraction.trim_end_matches('0');
    let short = if trimmed.is_empty() { integer.to_string() } else { format!("{integer}.{trimmed}") };
    if short == "0" || short.len() > 24 { format!("{v:e}") } else { short }
}
pub(crate) fn check_points(points: &[Point]) -> Result<()> {
    if points.len() > MAX_POINTS || points.iter().flatten().any(|v| !v.is_finite() || v.abs() > MAX_COORD) {
        return Err(invalid("measurement geometry must be finite, within 1e9 user units, and have at most 2048 vertices"));
    }
    Ok(())
}
pub fn distance(a: Point, b: Point) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    pub kind: Kind,
    pub value: f64,
    pub unit: String,
    pub label: String,
    pub delta_x: f64,
    pub delta_y: f64,
    pub angle: f64,
    pub length: f64,
    pub area: f64,
}
/// Live reading allows incomplete paths; adding a saved annotation validates its vertex count.
pub fn reading(kind: Kind, points: &[Point], scale: &Scale) -> Result<Reading> {
    check_points(points)?;
    scale.validate()?;
    let mut length = 0.0;
    for w in points.windows(2) {
        if let [a, b] = w {
            length += ((b[0] - a[0]) * scale.x).hypot((b[1] - a[1]) * scale.y);
        }
    }
    let area = if points.len() >= 3 {
        let origin = points.first().copied().unwrap_or_default();
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(points.len())
            .map(|(a, b)| ((a[0] - origin[0]) * (b[1] - origin[1]) - (b[0] - origin[0]) * (a[1] - origin[1])) * 0.5)
            .sum::<f64>()
            .abs()
            * scale.x
            * scale.y
            * scale.area_factor
    } else {
        0.0
    };
    let delta = match (points.first(), points.last()) {
        (Some(a), Some(b)) => [(b[0] - a[0]) * scale.x, (b[1] - a[1]) * scale.y],
        _ => [0.0; 2],
    };
    length *= scale.distance_factor;
    let value = if kind == Kind::Area { area } else { length };
    let unit = if kind == Kind::Area { scale.area_unit.clone() } else { scale.unit.clone() };
    let label = format!("{value:.precision$} {unit}", precision = usize::from(scale.precision));
    if !value.is_finite() || !length.is_finite() || !area.is_finite() || !delta.iter().all(|v| v.is_finite()) {
        return Err(invalid("measurement overflows its scale"));
    }
    Ok(Reading { kind, value, unit, label, delta_x: delta[0], delta_y: delta[1], angle: delta[1].atan2(delta[0]).to_degrees(), length, area })
}
#[derive(Clone, Debug, PartialEq)]
pub struct NewMeasurement {
    pub page: usize,
    pub kind: Kind,
    pub points: Vec<Point>,
    pub scale: Scale,
    pub style: Style,
    pub label: String,
    pub author: String,
    pub hvac: Option<hvac::Takeoff>,
}
/// An area's vertices without a repeated closing vertex (last == first), which some
/// writers include; the closing edge is implicit.
pub fn open_polygon(points: &[Point]) -> &[Point] {
    match points {
        [first, rest @ .., last] if rest.len() >= 2 && distance(*first, *last) < 1e-6 => points.get(..points.len() - 1).unwrap_or(points),
        _ => points,
    }
}
fn validate_geometry(kind: Kind, points: &[Point]) -> Result<()> {
    check_points(points)?;
    let points = if kind == Kind::Area { open_polygon(points) } else { points };
    match kind {
        Kind::Distance if points.len() != 2 => return Err(invalid("distance needs exactly two points")),
        Kind::Perimeter if points.len() < 2 => return Err(invalid("perimeter needs at least two points")),
        Kind::Area if points.len() < 3 => return Err(invalid("area needs at least three points")),
        _ => {}
    }
    if points.windows(2).any(|p| matches!(p,[a,b] if distance(*a,*b)<1e-6)) {
        return Err(invalid("adjacent measurement vertices must be distinct"));
    }
    if kind == Kind::Area {
        for (i, (a, b)) in points.iter().zip(points.iter().cycle().skip(1)).take(points.len()).enumerate() {
            for (j, (c, d)) in points.iter().zip(points.iter().cycle().skip(1)).take(points.len()).enumerate().skip(i + 2) {
                if i == 0 && j + 1 == points.len() {
                    continue;
                }
                if snap::intersection(*a, *b, *c, *d).is_some() {
                    return Err(invalid("area boundary must not intersect itself"));
                }
            }
        }
    }
    Ok(())
}
fn text(d: &Dict, k: &[u8]) -> String {
    d.get(k).and_then(Object::as_string).map(PdfString::to_text).unwrap_or_default()
}
fn nums(v: impl IntoIterator<Item = f64>) -> Object {
    Object::Array(v.into_iter().map(Object::Real).collect())
}
fn page(doc: &Document, index: usize) -> Result<simplypdf_model::Page> {
    simplypdf_model::pages(doc).get(index).cloned().ok_or_else(|| invalid("measurement page does not exist"))
}
fn annot(doc: &Document, page_index: usize, index: usize) -> Result<(ObjRef, Dict)> {
    let p = page(doc, page_index)?;
    let list = doc.resolve(p.dict.get(b"Annots").ok_or_else(|| invalid("page has no annotations"))?);
    let o = list.as_array().and_then(|a| a.get(index)).ok_or_else(|| invalid("measurement annotation does not exist"))?;
    let r = o.as_ref().ok_or_else(|| invalid("inline measurement annotations cannot be edited yet"))?;
    let o = doc.get(r);
    Ok((r, o.as_dict().cloned().ok_or_else(|| invalid("invalid annotation dictionary"))?))
}
pub fn add(doc: &mut Document, new: &NewMeasurement, meta: &Meta) -> Result<usize> {
    validate_geometry(new.kind, &new.points)?;
    if let Some(hvac) = &new.hvac {
        hvac.validate()?;
        if new.kind != Kind::Perimeter {
            return Err(invalid("HVAC takeoffs require a continuous length measurement"));
        }
    }
    let info = reading(new.kind, &new.points, &new.scale)?;
    if info.value <= 0.0 {
        return Err(invalid("measurement must have a positive length or area"));
    }
    if new.label.len() > 512 || new.author.len() > 512 {
        return Err(invalid("measurement label and author must be at most 512 bytes"));
    }
    let shape = match new.kind {
        Kind::Distance => Shape::Line {
            from: new.points.first().copied().ok_or_else(|| invalid("missing start"))?,
            to: new.points.last().copied().ok_or_else(|| invalid("missing end"))?,
            start: simplypdf_annot::LineEnding::None,
            end: simplypdf_annot::LineEnding::OpenArrow,
        },
        Kind::Perimeter => {
            Shape::PolyLine { vertices: new.points.clone(), start: simplypdf_annot::LineEnding::None, end: simplypdf_annot::LineEnding::None }
        }
        Kind::Area => Shape::Polygon { vertices: new.points.clone(), cloud: false },
    };
    let index = simplypdf_annot::add_annotation(
        doc,
        &NewAnnotation {
            page: new.page,
            shape,
            style: Style { color: new.hvac.as_ref().map_or(new.style.color, hvac::Takeoff::color), ..new.style.clone() },
            contents: info.label.clone(),
            author: new.author.clone(),
        },
        meta,
    )?;
    let (r, mut d) = annot(doc, new.page, index)?;
    d.set(b"IT".to_vec(), Object::name(new.kind.intent()));
    d.set(b"Measure".to_vec(), Object::Dict(new.scale.dictionary()?));
    d.set(b"Subj".to_vec(), PdfString::text(new.kind.name()));
    if let Some(hvac) = &new.hvac {
        let mut props = Dict::new();
        for (key, value) in [
            (b"Profile".as_slice(), &hvac.profile),
            (b"Material".as_slice(), &hvac.material),
            (b"Size".as_slice(), &hvac.size),
            (b"Service".as_slice(), &hvac.service),
        ] {
            props.set(key.to_vec(), PdfString::text(value));
        }
        d.set(b"SimplyPDFHVAC".to_vec(), Object::Dict(props));
    }
    d.set(b"PCMeasureLabel".to_vec(), PdfString::text(&new.label));
    d.set(b"PCMeasureValue".to_vec(), PdfString::text(&info.label));
    if new.kind == Kind::Distance {
        d.set(b"LE".to_vec(), Object::Array(vec![Object::name("OpenArrow"), Object::name("OpenArrow")]));
        d.set(b"Cap".to_vec(), Object::Bool(true));
        d.set(b"CP".to_vec(), Object::name("Top"));
    }
    // Leave room for the readable numeric caption above the geometry.
    if let Some(rect) = d.get(b"Rect").and_then(Object::as_array) {
        let values: Option<Vec<f64>> = rect.iter().map(Object::as_f64).collect();
        if let Some(v) = values.filter(|v| v.len() == 4) {
            let width = (info.label.len() as f64 * 6.0).max(40.0);
            let cx = (v[0] + v[2]) * 0.5;
            d.set(b"Rect".to_vec(), nums([v[0].min(cx - width / 2.0), v[1], v[2].max(cx + width / 2.0), v[3] + 16.0]));
        }
    }
    doc.update_dict(r, |target| *target = d).map_err(|e| invalid(&e.to_string()))?;
    simplypdf_annot::set_appearance(doc, r)?;
    Ok(index)
}
/// Changes to an existing takeoff, without moving its measured geometry.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeasurementPatch {
    pub value: Option<f64>,
    pub unit: Option<String>,
    pub label: Option<String>,
    pub author: Option<String>,
    pub hvac: Option<hvac::Takeoff>,
    pub visible: Option<bool>,
}

pub fn update(doc: &mut Document, page: usize, index: usize, patch: &MeasurementPatch) -> Result<()> {
    let (r, mut d) = annot(doc, page, index)?;
    let kind = match d.get(b"IT").and_then(Object::as_name) {
        Some(b"LineDimension") => Kind::Distance,
        Some(b"PolyLineDimension") => Kind::Perimeter,
        Some(b"PolygonDimension") => Kind::Area,
        _ => return Err(invalid("annotation is not a supported measurement")),
    };
    let mut m = read_measurement(doc, &d, kind, page, index)?;
    if let Some(value) = patch.value {
        if !value.is_finite() || value <= 0.0 || m.reading.value <= 0.0 {
            return Err(invalid("quantity must be finite and positive"));
        }
        let factor = value / m.reading.value;
        if kind == Kind::Area {
            m.scale.area_factor *= factor;
        } else {
            m.scale.distance_factor *= factor;
        }
        m.scale.ratio = format!("{} (takeoff quantity adjusted)", m.scale.ratio.split(" (takeoff quantity adjusted)").next().unwrap_or(""));
    }
    if let Some(unit) = &patch.unit {
        if kind == Kind::Area {
            m.scale.area_unit = unit.clone();
        } else {
            m.scale.unit = unit.clone();
        }
    }
    let reading = reading(kind, &m.points, &m.scale)?;
    d.set(b"Measure".to_vec(), Object::Dict(m.scale.dictionary()?));
    d.set(b"Contents".to_vec(), PdfString::text(&reading.label));
    d.set(b"PCMeasureValue".to_vec(), PdfString::text(&reading.label));
    for (key, value) in [(b"PCMeasureLabel".as_slice(), &patch.label), (b"T".as_slice(), &patch.author)] {
        if let Some(value) = value {
            if value.len() > 512 || value.chars().any(char::is_control) {
                return Err(invalid("takeoff text must be at most 512 printable bytes"));
            }
            d.set(key.to_vec(), PdfString::text(value));
        }
    }
    if let Some(hvac) = &patch.hvac {
        hvac.validate()?;
        if kind != Kind::Perimeter {
            return Err(invalid("HVAC takeoffs require continuous length"));
        }
        let mut props = Dict::new();
        for (key, value) in [
            (b"Profile".as_slice(), &hvac.profile),
            (b"Material".as_slice(), &hvac.material),
            (b"Size".as_slice(), &hvac.size),
            (b"Service".as_slice(), &hvac.service),
        ] {
            props.set(key.to_vec(), PdfString::text(value));
        }
        d.set(b"SimplyPDFHVAC".to_vec(), Object::Dict(props));
        d.set(b"C".to_vec(), nums(hvac.color()));
    }
    if let Some(visible) = patch.visible {
        let flags = d.get(b"F").and_then(Object::as_int).unwrap_or(0);
        d.set(b"F".to_vec(), Object::Int(if visible { flags & !34 } else { flags | 2 }));
    }
    doc.update_dict(r, |target| *target = d).map_err(|e| invalid(&e.to_string()))?;
    simplypdf_annot::set_appearance(doc, r)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Measurement {
    pub visible: bool,
    pub page: usize,
    pub index: usize,
    pub id: String,
    pub author: String,
    pub label: String,
    pub points: Vec<Point>,
    pub scale: Scale,
    pub reading: Reading,
    pub hvac: Option<hvac::Takeoff>,
}
/// A measurement annotation that couldn't be read (unsupported scale format, invalid
/// geometry). Its PDF data is left untouched.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unsupported {
    pub page: usize,
    pub index: usize,
    pub reason: String,
}
/// Saved measurements plus the ones that were skipped.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Listing {
    pub measurements: Vec<Measurement>,
    pub unsupported: Vec<Unsupported>,
    /// The annotation or retained-size limit stopped enumeration early.
    pub truncated: bool,
}
const MAX_ANNOTATIONS: usize = 100_000;
/// Points and text one listing keeps, as counted by [`retained`]: about a thousand
/// measurements of [`MAX_POINTS`] points each.
const MAX_LISTED_BYTES: usize = 32 << 20;
/// The bytes a listed measurement keeps in points and text.
fn retained(m: &Measurement) -> usize {
    let s = &m.scale;
    let hvac_bytes = m.hvac.as_ref().map_or(0, |hvac| hvac.profile.len() + hvac.material.len() + hvac.size.len() + hvac.service.len());
    [hvac_bytes, m.id.len(), m.author.len(), m.label.len(), s.unit.len(), s.area_unit.len(), s.ratio.len()]
        .into_iter()
        .fold(m.points.len().saturating_mul(std::mem::size_of::<Point>()), usize::saturating_add)
}
fn read_measurement(doc: &Document, d: &Dict, kind: Kind, page: usize, index: usize) -> Result<Measurement> {
    let scale = Scale::read(doc, d.get(b"Measure").ok_or_else(|| invalid("measurement has no scale"))?)?;
    let key = if kind == Kind::Distance { &b"L"[..] } else { b"Vertices" };
    let o = doc.resolve(d.get(key).ok_or_else(|| invalid("measurement has no vertices"))?);
    let a = o.as_array().ok_or_else(|| invalid("invalid measurement vertices"))?;
    if a.len() % 2 != 0 || a.len() > MAX_POINTS * 2 {
        return Err(invalid("invalid measurement vertex count"));
    }
    let v: Vec<f64> = a.iter().map(|n| doc.resolve(n).as_f64().ok_or_else(|| invalid("invalid vertex"))).collect::<Result<_>>()?;
    let points: Vec<Point> = v.as_chunks::<2>().0.to_vec();
    validate_geometry(kind, &points)?;
    let reading = reading(kind, &points, &scale)?;
    let hvac = d.get(b"SimplyPDFHVAC").or_else(|| d.get(b"PdfCraftHVAC")).and_then(Object::as_dict).map(|props| hvac::Takeoff {
        profile: text(props, b"Profile"),
        material: text(props, b"Material"),
        size: text(props, b"Size"),
        service: text(props, b"Service"),
    });
    Ok(Measurement {
        visible: d.get(b"F").and_then(Object::as_int).unwrap_or(0) & 34 == 0,
        hvac,
        page,
        index,
        id: text(d, b"NM"),
        author: text(d, b"T"),
        label: text(d, b"PCMeasureLabel"),
        points,
        scale,
        reading,
    })
}
/// Every measurement annotation. One that can't be read is reported in `unsupported`
/// rather than failing the whole list.
pub fn list(doc: &Document) -> Listing {
    let mut out = Listing::default();
    let mut count = 0usize;
    let mut kept = 0usize;
    let mut seen = std::collections::HashSet::new();
    for (page, p) in simplypdf_model::pages(doc).iter().enumerate() {
        let Some(o) = p.dict.get(b"Annots") else { continue };
        let o = doc.resolve(o);
        let Some(arr) = o.as_array() else { continue };
        for (index, a) in arr.iter().enumerate() {
            count = count.saturating_add(1);
            if count > MAX_ANNOTATIONS {
                out.truncated = true;
                return out;
            }
            // One annotation object under several entries or pages is one measurement.
            if let Some(r) = a.as_ref()
                && !seen.insert(r)
            {
                continue;
            }
            let o = doc.resolve(a);
            let Some(d) = o.as_dict() else { continue };
            let kind = match d.name(b"IT") {
                Some(b"LineDimension") => Kind::Distance,
                Some(b"PolyLineDimension") => Kind::Perimeter,
                Some(b"PolygonDimension") => Kind::Area,
                _ => continue,
            };
            match read_measurement(doc, d, kind, page, index) {
                Ok(m) => {
                    kept = kept.saturating_add(retained(&m));
                    if kept > MAX_LISTED_BYTES {
                        out.truncated = true;
                        return out;
                    }
                    out.measurements.push(m);
                }
                Err(e) => out.unsupported.push(Unsupported { page, index, reason: e.to_string() }),
            }
        }
    }
    out
}
// Control characters cannot safely serve as durable spreadsheet row keys.
fn valid_row_id(id: &str) -> bool {
    !id.is_empty()
        && id.trim() == id
        // CSV formula escaping must not change the persistent row key.
        && !id.trim_start().starts_with(['=', '+', '-', '@', '\''])
        && !id
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
}

/// Assign persistent, unique PDF /NM names to measurements imported without them or
/// with duplicate names. Preserve the first occurrence of an existing name.
/// Never rewrite unrelated annotations; unsupported measurements remain untouched.
pub fn normalize_ids(doc: &mut Document) -> Result<usize> {
    let listing = list(doc);
    if listing.truncated {
        return Err(invalid("cannot normalize a truncated measurement listing"));
    }
    // Keep generated measurement IDs distinct from IDs on other PDF annotations.
    let mut reserved: std::collections::HashSet<String> =
        listing.measurements.iter().map(|m| m.id.clone()).filter(|id| !id.trim().is_empty()).collect();
    let measurement_positions: std::collections::HashSet<(usize, usize)> = listing.measurements.iter().map(|m| (m.page, m.index)).collect();
    let measurement_refs: std::collections::HashSet<_> =
        listing.measurements.iter().filter_map(|m| annot(doc, m.page, m.index).ok().map(|(reference, _)| reference)).collect();
    let mut other_ids = std::collections::HashSet::new();
    for (page_index, page) in simplypdf_model::pages(doc).into_iter().enumerate() {
        let Some(annots) = page.dict.get(b"Annots") else { continue };
        let resolved = doc.resolve(annots);
        let Some(annots) = resolved.as_array() else { continue };
        for (annot_index, annot) in annots.iter().enumerate() {
            let resolved = doc.resolve(annot);
            let Some(dict) = resolved.as_dict() else { continue };
            let id = text(dict, b"NM");
            if !id.trim().is_empty() {
                reserved.insert(id.clone());
                if !measurement_positions.contains(&(page_index, annot_index))
                    && !annot.as_ref().is_some_and(|reference| measurement_refs.contains(&reference))
                {
                    other_ids.insert(id);
                }
            }
        }
    }
    // Count supported row references before choosing which IDs to preserve.
    // Even a single repair would mutate both rows if they share an annotation.
    let mut row_refs = std::collections::HashMap::new();
    for m in &listing.measurements {
        if let Ok((reference, _)) = annot(doc, m.page, m.index) {
            *row_refs.entry(reference).or_insert(0usize) += 1;
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut next = 1usize;
    let mut changes = Vec::new();
    for m in listing.measurements {
        if valid_row_id(&m.id) && !other_ids.contains(&m.id) && seen.insert(m.id.clone()) {
            continue;
        }
        let id = loop {
            let candidate = format!("simplypdf-measure-{next}");
            next += 1;
            if !reserved.contains(&candidate) && seen.insert(candidate.clone()) {
                break candidate;
            }
        };
        // Resolve every target before writing, so inline or invalid annotations
        // do not cause a partially normalized document.
        let (reference, _) = annot(doc, m.page, m.index)?;
        changes.push((reference, id));
    }
    // A shared annotation reference cannot represent two independent row identities.
    let mut targets = std::collections::HashSet::new();
    for (reference, _) in &changes {
        if row_refs.get(reference).copied().unwrap_or(0) > 1 || !targets.insert(*reference) {
            return Err(invalid("measurement annotation is referenced more than once"));
        }
    }
    let count = changes.len();
    for (reference, id) in changes {
        doc.update_dict(reference, |d| d.set(b"NM".to_vec(), PdfString::text(&id))).map_err(|e| invalid(&e.to_string()))?;
    }
    Ok(count)
}
/// Report how many imported measurement IDs require normalization without mutating the PDF.
/// This includes IDs that collide with unrelated annotations, so callers can
/// warn before saving a document with repaired identities.
pub fn pending_id_repairs(doc: &Document) -> Result<usize> {
    let mut preview = doc.clone();
    normalize_ids(&mut preview)
}

/// Upgrade legacy measurement IDs in-place, then return a complete export listing.
/// The caller must save the document to persist any assigned IDs across sessions.
pub fn prepare_export(doc: &mut Document) -> Result<Listing> {
    prepare_export_with_changes(doc).map(|(listing, _)| listing)
}

/// Return a stable export snapshot and the number of legacy IDs repaired.
/// Persist the mutated PDF before publishing the snapshot for durable identity.
pub fn prepare_export_with_changes(doc: &mut Document) -> Result<(Listing, usize)> {
    // Validate a detached copy first. An invalid export must not leave the
    // caller's live document with partially migrated annotation identities.
    let mut candidate = doc.clone();
    let changed = normalize_ids(&mut candidate)?;
    let listing = list(&candidate);
    csv_checked(&listing)?;
    if changed != 0 {
        *doc = candidate;
    }
    Ok((listing, changed))
}

/// Most viewports [`set_scale`] gives a page, and most [`scale_at`] reads.
const MAX_VIEWPORTS: usize = 1024;

#[cfg(test)]
thread_local! {
    /// Numbers read from viewport `/BBox` arrays.
    pub(crate) static VIEWPORT_NUMBERS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Last containing viewport wins, using the first point of the measurement (ISO 32000-2 §12.9).
/// Outside every viewport the page measures true size in inches.
pub fn scale_at(doc: &Document, page_index: usize, at: Point) -> Result<Scale> {
    scale_at_or(doc, page_index, at, 1.0 / 72.0, "in")
}
/// [`scale_at`], but outside every viewport the page measures true size in `unit`, of which there
/// are `per_point` in a PDF point (25.4 / 72 for millimetres).
pub fn scale_at_or(doc: &Document, page_index: usize, at: Point, per_point: f64, unit: &str) -> Result<Scale> {
    check_points(&[at])?;
    if !per_point.is_finite() || per_point <= 0.0 {
        return Err(invalid("measurement scale must be finite and positive"));
    }
    let p = page(doc, page_index)?;
    if let Some(o) = p.dict.get(b"VP") {
        let o = doc.resolve(o);
        let arr = o.as_array().ok_or_else(|| invalid("invalid page viewports"))?;
        // The last viewports win; a page holds at most MAX_VIEWPORTS of its own.
        for viewport in arr.iter().rev().take(MAX_VIEWPORTS) {
            let o = doc.resolve(viewport);
            let Some(d) = o.as_dict() else { continue };
            if let Some(bbox) = d.get(b"BBox") {
                let o = doc.resolve(bbox);
                let b: Option<Vec<f64>> = o.as_array().filter(|a| a.len() == 4).and_then(|a| {
                    #[cfg(test)]
                    VIEWPORT_NUMBERS_READ.with(|n| n.set(n.get() + a.len()));
                    a.iter().map(|v| doc.resolve(v).as_f64()).collect()
                });
                if let Some(b) = b.filter(|b| b.len() == 4 && b.iter().all(|v| v.is_finite()))
                    && at[0] >= b[0].min(b[2])
                    && at[0] <= b[0].max(b[2])
                    && at[1] >= b[1].min(b[3])
                    && at[1] <= b[1].max(b[3])
                {
                    return Scale::read(doc, d.get(b"Measure").ok_or_else(|| invalid("viewport has no measurement scale"))?);
                }
            }
        }
    }
    Scale::new(p.user_unit(doc) * per_point, unit, 2)
}
/// Add a named rectangular viewport. Existing viewports are preserved in drawing order.
pub fn set_scale(doc: &mut Document, page_index: usize, bbox: [f64; 4], name: &str, scale: &Scale) -> Result<()> {
    check_points(&[[bbox[0], bbox[1]], [bbox[2], bbox[3]]])?;
    if bbox[2] <= bbox[0] || bbox[3] <= bbox[1] || name.len() > 256 {
        return Err(invalid("viewport needs a positive rectangle and a name of at most 256 bytes"));
    }
    let p = page(doc, page_index)?;
    let vp = p.dict.get(b"VP");
    let mut list = match vp {
        Some(o) => doc.resolve(o).as_array().cloned().ok_or_else(|| invalid("invalid page viewports"))?,
        None => Vec::new(),
    };
    if list.len() >= MAX_VIEWPORTS {
        return Err(invalid("page has too many measurement viewports"));
    }
    let mut d = Dict::new();
    d.set(b"Type".to_vec(), Object::name("Viewport"));
    d.set(b"BBox".to_vec(), nums(bbox));
    d.set(b"Name".to_vec(), PdfString::text(name));
    d.set(b"Measure".to_vec(), Object::Dict(scale.dictionary()?));
    list.push(Object::Dict(d));
    // An indirect /VP array stays indirect (it may be shared); otherwise the page holds it.
    match vp.and_then(Object::as_ref) {
        Some(r) => doc.set(r, Object::Array(list)),
        None => doc.update_dict(p.obj, |d| d.set(b"VP".to_vec(), Object::Array(list))).map_err(|e| invalid(&e.to_string()))?,
    }
    Ok(())
}
/// Version of the shared CSV/XLSX takeoff row contract. Existing columns retain their order.
pub const TAKEOFF_SCHEMA_VERSION: u32 = 1;
/// Shared headings; CSV and XLSX use the same column order and engine measurements.
pub const TAKEOFF_COLUMNS: [&str; 14] = [
    "Page",
    "Index",
    "Type",
    "Value",
    "Unit",
    "Label",
    "Author",
    "Scale",
    "Annotation ID",
    "HVAC profile",
    "Material",
    "Nominal size",
    "System",
    "Schema version",
];

/// Export only a complete listing with durable, unambiguous row identifiers.
/// Call normalize_ids before this for legacy PDFs with missing or duplicate /NM values.
pub fn csv_checked(listing: &Listing) -> Result<String> {
    validate_export_listing(listing)?;
    Ok(csv(&listing.measurements))
}

/// Validate the shared takeoff contract without allocating a CSV document.
pub fn validate_export_listing(listing: &Listing) -> Result<()> {
    if listing.truncated {
        return Err(invalid("cannot export an incomplete measurement listing"));
    }
    validate_export_measurements(&listing.measurements)
}

/// Validate borrowed measurement rows without copying their geometry or metadata.
fn validate_export_measurements(measurements: &[Measurement]) -> Result<()> {
    let mut ids = std::collections::HashSet::new();
    for measurement in measurements {
        if measurement.page == usize::MAX || measurement.index == usize::MAX {
            return Err(invalid("measurement page and annotation index must support one-based export"));
        }
        measurement.scale.validate()?;
        validate_geometry(measurement.reading.kind, &measurement.points)?;
        if [measurement.reading.value, measurement.reading.length, measurement.reading.area].iter().any(|v| !v.is_finite() || *v < 0.0)
            || [measurement.reading.delta_x, measurement.reading.delta_y, measurement.reading.angle].iter().any(|v| !v.is_finite())
        {
            return Err(invalid("measurement values must be finite and nonnegative before export"));
        }
        if !valid_row_id(&measurement.id) || !ids.insert(measurement.id.as_str()) {
            return Err(invalid("measurement IDs must be nonempty, control-free and unique before export"));
        }
    }
    Ok(())
}

/// Deterministic content fingerprint for detecting takeoff changes before workbook refresh.
/// This is a change token, not a cryptographic integrity hash.
pub fn snapshot_fingerprint(listing: &Listing) -> Result<String> {
    let csv = csv_checked(listing)?;
    let mut hash = 0xcbf29ce484222325u64;
    // Include skipped imported annotations: their appearance or resolution must
    // invalidate a published snapshot even if supported rows are unchanged.
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    feed(&(csv.len() as u64).to_le_bytes());
    feed(csv.as_bytes());
    // Visibility is not a CSV column, but affects downstream takeoff selection.
    for measurement in &listing.measurements {
        feed(&[u8::from(measurement.visible)]);
        // Derived quantities are consumed by downstream formulas even when the exported value is unchanged.
        for quantity in [
            measurement.reading.length,
            measurement.reading.area,
            measurement.reading.delta_x,
            measurement.reading.delta_y,
            measurement.reading.angle,
        ] {
            feed(&quantity.to_bits().to_le_bytes());
        }
        // Calibration changes can affect future quantities even when the current value is unchanged.
        for factor in [measurement.scale.x, measurement.scale.y, measurement.scale.distance_factor, measurement.scale.area_factor] {
            feed(&factor.to_bits().to_le_bytes());
        }
        feed(&[measurement.scale.precision]);
        for unit in [&measurement.scale.unit, &measurement.scale.area_unit] {
            feed(&(unit.len() as u64).to_le_bytes());
            feed(unit.as_bytes());
        }
        // Equal quantities can describe different locations or shapes.
        feed(&(measurement.points.len() as u64).to_le_bytes());
        for point in &measurement.points {
            for coordinate in point {
                feed(&coordinate.to_bits().to_le_bytes());
            }
        }
        // CSV formula escaping is not injective: a literal apostrophe can
        // produce the same cell as an escaped formula. Hash raw text as well.
        for value in [&measurement.id, &measurement.reading.unit, &measurement.label, &measurement.author, &measurement.scale.ratio] {
            feed(&(value.len() as u64).to_le_bytes());
            feed(value.as_bytes());
        }
        if let Some(hvac) = &measurement.hvac {
            feed(&[1]);
            for value in [&hvac.profile, &hvac.material, &hvac.size, &hvac.service] {
                feed(&(value.len() as u64).to_le_bytes());
                feed(value.as_bytes());
            }
        } else {
            feed(&[0]);
        }
    }
    feed(&(listing.unsupported.len() as u64).to_le_bytes());
    for skipped in &listing.unsupported {
        feed(&(skipped.page as u64).to_le_bytes());
        feed(&(skipped.index as u64).to_le_bytes());
        feed(&(skipped.reason.len() as u64).to_le_bytes());
        feed(skipped.reason.as_bytes());
    }
    Ok(format!("v{TAKEOFF_SCHEMA_VERSION}-{hash:016x}"))
}

/// Check whether a validated takeoff snapshot differs from the last published token.
/// Missing tokens always require an initial publication; malformed listings fail closed.
pub fn snapshot_needs_refresh(listing: &Listing, published: Option<&str>) -> Result<bool> {
    let current = snapshot_fingerprint(listing)?;
    Ok(published != Some(current.as_str()))
}

/// Explain why a published takeoff snapshot needs to be refreshed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicationState {
    Unpublished,
    Current,
    Stale,
    IncompatibleSchema,
}

/// Validated snapshot metadata for publication status and refresh decisions.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SnapshotStatus {
    pub schema_version: u32,
    pub fingerprint: String,
    pub measurement_count: usize,
    pub unsupported_count: usize,
    pub needs_refresh: bool,
    pub publication_state: PublicationState,
}

/// A publication token is the version prefix followed by exactly 16 lowercase hex digits.
fn valid_publication_token(token: &str) -> bool {
    let Some(hash) = token.strip_prefix(&format!("v{TAKEOFF_SCHEMA_VERSION}-")) else {
        return false;
    };
    hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn snapshot_status(listing: &Listing, published: Option<&str>) -> Result<SnapshotStatus> {
    let fingerprint = snapshot_fingerprint(listing)?;
    let publication_state = match published {
        None => PublicationState::Unpublished,
        Some(token) if token == fingerprint => PublicationState::Current,
        Some(token) if !valid_publication_token(token) => PublicationState::IncompatibleSchema,
        Some(_) => PublicationState::Stale,
    };
    let needs_refresh = publication_state != PublicationState::Current;
    Ok(SnapshotStatus {
        schema_version: TAKEOFF_SCHEMA_VERSION,
        fingerprint,
        measurement_count: listing.measurements.len(),
        unsupported_count: listing.unsupported.len(),
        needs_refresh,
        publication_state,
    })
}

pub fn csv(measurements: &[Measurement]) -> String {
    // A spreadsheet may ignore leading whitespace and control characters when
    // deciding whether a quoted CSV cell starts a formula. Escape the *first*
    // dangerous non-whitespace character rather than trusting CSV quoting.
    let field = |s: &str| {
        // Some spreadsheet importers ignore leading control characters before
        // interpreting a formula. Treat any leading control code as unsafe.
        let dangerous = s.chars().next().is_some_and(char::is_control)
            || s.chars()
                .find(|ch| {
                    !ch.is_whitespace()
                        && !ch.is_control()
                        && !matches!(
                            ch,
                            '\u{feff}'
                                | '\u{00ad}'
                                | '\u{034f}'
                                | '\u{061c}'
                                | '\u{180e}'
                                | '\u{200b}'
                                | '\u{200c}'
                                | '\u{200d}'
                                | '\u{200e}'
                                | '\u{200f}'
                                | '\u{202a}'..='\u{202e}'
                                | '\u{2060}'..='\u{2069}'
                        )
                })
                .is_some_and(|ch| matches!(ch, '=' | '+' | '-' | '@'));
        let prefix = if dangerous { "'" } else { "" };
        format!("\"{prefix}{}\"", s.replace('"', "\"\""))
    };
    let mut out = TAKEOFF_COLUMNS.join(",");
    out.push_str("\r\n");
    for m in measurements {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
            m.page.saturating_add(1),
            m.index.saturating_add(1),
            m.reading.kind.name(),
            m.reading.value,
            field(&m.reading.unit),
            field(&m.label),
            field(&m.author),
            field(&m.scale.ratio),
            field(&m.id),
            field(m.hvac.as_ref().map_or("", |h| h.profile.as_str())),
            field(m.hvac.as_ref().map_or("", |h| h.material.as_str())),
            field(m.hvac.as_ref().map_or("", |h| h.size.as_str())),
            field(m.hvac.as_ref().map_or("", |h| h.service.as_str())),
            TAKEOFF_SCHEMA_VERSION
        ));
    }
    out
}

#[cfg(test)]
mod tests;

/// Display points (top-left, y down, after Rotate/UserUnit) to PDF user space.
pub fn view_to_user(doc: &Document, page_index: usize, at: Point) -> Result<Point> {
    check_points(&[at])?;
    let page = page(doc, page_index)?;
    let (_, height) = page.display_size(doc);
    let m = simplypdf_content::Matrix(page.view_matrix(doc));
    let (x, y) = m.apply(at[0], height - at[1]);
    check_points(&[[x, y]])?;
    Ok([x, y])
}
pub fn user_to_view(doc: &Document, page_index: usize, at: Point) -> Result<Point> {
    check_points(&[at])?;
    let page = page(doc, page_index)?;
    let (_, height) = page.display_size(doc);
    let m = simplypdf_content::Matrix(page.view_matrix(doc)).invert().ok_or_else(|| invalid("invalid page transform"))?;
    let (x, y) = m.apply(at[0], at[1]);
    let view = [x, height - y];
    check_points(&[view])?;
    Ok(view)
}
