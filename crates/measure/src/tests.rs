use super::*;
use simplypdf_cos::{SaveOptions, write_full};
use simplypdf_testkit::Pdf;
use std::sync::Arc;
fn fixture(content: &str, attrs: &str, extra: &[&str]) -> Document {
    fixture_with("4 0 R", content, attrs, extra)
}
fn fixture_with(contents: &str, content: &str, attrs: &str, extra: &[&str]) -> Document {
    let pdf = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /Contents {contents} /Resources << /XObject << /Nested 5 0 R >> >> {attrs} >>"))
        .stream("", content)
        .objs(extra);
    Document::open(Arc::new(pdf.build())).unwrap()
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8, "{a} != {b}");
}
fn new(kind: Kind, points: Vec<Point>) -> NewMeasurement {
    NewMeasurement {
        hvac: None,
        page: 0,
        kind,
        points,
        scale: Scale::new(2.0, "m", 3).unwrap(),
        style: Style { color: [0.0, 0.47, 0.84], ..Style::default() },
        label: "Room 1".into(),
        author: "A".into(),
    }
}
#[test]
fn calibrated_lengths_concave_areas_and_axis_scales() {
    let scale = Scale::calibrate([20.0, 30.0], [23.0, 34.0], 10.0, "m", 3).unwrap();
    let distance = reading(Kind::Distance, &[[20.0, 30.0], [23.0, 34.0]], &scale).unwrap();
    close(distance.value, 10.0);
    close(distance.delta_x, 6.0);
    close(distance.delta_y, 8.0);
    assert_eq!(distance.label, "10.000 m");
    let path = [[0.0, 0.0], [3.0, 0.0], [3.0, 4.0], [0.0, 0.0]];
    close(reading(Kind::Perimeter, &path, &scale).unwrap().value, 24.0);
    let concave = [[1e8, 1e8], [1e8 + 3.0, 1e8], [1e8 + 3.0, 1e8 + 1.0], [1e8 + 1.0, 1e8 + 1.0], [1e8 + 1.0, 1e8 + 3.0], [1e8, 1e8 + 3.0]];
    close(reading(Kind::Area, &concave, &scale).unwrap().value, 20.0);
    let reversed: Vec<_> = concave.into_iter().rev().collect();
    close(reading(Kind::Area, &reversed, &scale).unwrap().value, 20.0);
    let anisotropic = Scale { y: 3.0, ..Scale::new(2.0, "m", 2).unwrap() };
    close(reading(Kind::Distance, &[[0.0, 0.0], [3.0, 4.0]], &anisotropic).unwrap().value, 180f64.sqrt());
    close(reading(Kind::Area, &[[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]], &anisotropic).unwrap().value, 36.0);
}
#[test]
fn extreme_valid_measurement_scales_keep_derived_values_finite() {
    let scale = Scale { area_factor: 1e12, distance_factor: 1e12, ..Scale::new(1e12, "m", 2).unwrap() };
    let points = [[-1e9, -1e9], [1e9, -1e9], [1e9, 1e9], [-1e9, 1e9]];
    for kind in [Kind::Distance, Kind::Perimeter, Kind::Area] {
        let reading = reading(kind, &points, &scale).unwrap();
        assert!(reading.value.is_finite());
        assert!(reading.length.is_finite());
        assert!(reading.area.is_finite());
        assert!(reading.delta_x.is_finite() && reading.delta_y.is_finite());
        assert!(reading.angle.is_finite());
    }
}
#[test]
fn viewport_precedence_first_point_user_unit_and_roundtrip() {
    let mut d = fixture("", "/UserUnit 2 /Rotate 90 /CropBox [10 20 210 320]", &[]);
    close(scale_at(&d, 0, [50.0, 50.0]).unwrap().x, 2.0 / 72.0);
    set_scale(&mut d, 0, [10.0, 20.0, 210.0, 320.0], "large", &Scale::new(1.0, "m", 2).unwrap()).unwrap();
    set_scale(&mut d, 0, [20.0, 30.0, 50.0, 60.0], "detail", &Scale::new(10.0, "m", 4).unwrap()).unwrap();
    close(scale_at(&d, 0, [25.0, 35.0]).unwrap().x, 10.0);
    close(scale_at(&d, 0, [100.0, 100.0]).unwrap().x, 1.0);
    // An annotation carries the chosen scale even when its second point leaves the viewport.
    let mut m = new(Kind::Distance, vec![[25.0, 35.0], [100.0, 35.0]]);
    m.scale = scale_at(&d, 0, m.points[0]).unwrap();
    add(&mut d, &m, &Meta { date: None, id: "measure".into() }).unwrap();
    let bytes = write_full(&d, &SaveOptions::default()).unwrap();
    let reopened = Document::open(Arc::new(bytes)).unwrap();
    let measurements = list(&reopened).measurements;
    close(measurements[0].reading.value, 750.0);
    assert_eq!(measurements[0].id, "measure");
    assert_eq!(scale_at(&reopened, 0, [25.0, 35.0]).unwrap().precision, 4);
}
#[test]
fn versioned_takeoff_schema_preserves_ids_after_save_and_reopen() {
    assert_eq!(TAKEOFF_SCHEMA_VERSION, 1);
    assert_eq!(TAKEOFF_COLUMNS.len(), 14);
    assert_eq!(TAKEOFF_COLUMNS[8], "Annotation ID");
    assert_eq!(TAKEOFF_COLUMNS[13], "Schema version");
    let mut doc = fixture("", "", &[]);
    let mut measurement = new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]);
    measurement.label = "pipe run".into();
    add(&mut doc, &measurement, &Meta { date: None, id: "stable-id-42".into() }).unwrap();
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    let rows = list(&reopened).measurements;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "stable-id-42");
    let exported = csv(&rows);
    let lines: Vec<&str> = exported.trim_end().split("\r\n").collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0], TAKEOFF_COLUMNS.join(","));
    assert!(lines[1].contains("\"stable-id-42\""));
    assert!(lines[1].ends_with(",1"));
}
#[test]
fn prepare_export_repairs_ids_and_persists_only_validated_snapshot() {
    let mut doc = fixture("", "", &[]);
    for id in ["same", "same", ""] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let (snapshot, repaired) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(repaired, 2);
    assert_eq!(snapshot.measurements.len(), 3);
    assert_eq!(snapshot.measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["same", "simplypdf-measure-1", "simplypdf-measure-2"]);
    assert_eq!(csv_checked(&snapshot).unwrap().matches("simplypdf-measure-").count(), 2);
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(
        list(&reopened).measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["same", "simplypdf-measure-1", "simplypdf-measure-2"]
    );
    let (_, repaired_again) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(repaired_again, 0);
}
#[test]
fn imported_measurement_ids_are_unique_and_persist() {
    let mut d = fixture("", "", &[]);
    for id in ["dup", "dup", "", "simplypdf-measure-1"] {
        add(&mut d, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert_eq!(normalize_ids(&mut d).unwrap(), 2);
    let expected = ["dup", "simplypdf-measure-2", "simplypdf-measure-3", "simplypdf-measure-1"];
    assert_eq!(list(&d).measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), expected);
    assert_eq!(normalize_ids(&mut d).unwrap(), 0);
    let bytes = write_full(&d, &SaveOptions::default()).unwrap();
    let reopened = Document::open(Arc::new(bytes)).unwrap();
    assert_eq!(list(&reopened).measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), expected);
}
#[test]
fn normalize_ids_preserves_unrelated_annotation_fields() {
    let mut d = fixture("", "", &[]);
    for id in ["repeat", "repeat"] {
        add(&mut d, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let (first, _) = annot(&d, 0, 0).unwrap();
    let (second, _) = annot(&d, 0, 1).unwrap();
    d.update_dict(first, |dict| dict.set(b"VendorKey".to_vec(), Object::Int(42))).unwrap();
    d.update_dict(second, |dict| dict.set(b"VendorKey".to_vec(), Object::Int(99))).unwrap();
    assert_eq!(normalize_ids(&mut d).unwrap(), 1);
    assert_eq!(annot(&d, 0, 0).unwrap().1.int(b"VendorKey"), Some(42));
    assert_eq!(annot(&d, 0, 1).unwrap().1.int(b"VendorKey"), Some(99));
    let reopened = Document::open(Arc::new(write_full(&d, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(list(&reopened).measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["repeat", "simplypdf-measure-1"]);
    assert_eq!(annot(&reopened, 0, 0).unwrap().1.int(b"VendorKey"), Some(42));
    assert_eq!(annot(&reopened, 0, 1).unwrap().1.int(b"VendorKey"), Some(99));
}
#[test]
fn standard_annotations_captions_restyle_move_and_unknown_keys() {
    let mut d = fixture("", "", &[]);
    let meta = Meta { date: None, id: String::new() };
    for m in [
        new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]),
        new(Kind::Perimeter, vec![[20.0, 0.0], [23.0, 0.0], [23.0, 4.0]]),
        new(Kind::Area, vec![[40.0, 0.0], [43.0, 0.0], [43.0, 4.0]]),
    ] {
        add(&mut d, &m, &meta).unwrap();
    }
    assert_eq!(list(&d).measurements.iter().map(|m| m.reading.value).collect::<Vec<_>>(), vec![10.0, 14.0, 24.0]);
    let (r, dict) = annot(&d, 0, 0).unwrap();
    assert_eq!(dict.name(b"IT"), Some(&b"LineDimension"[..]));
    d.update_dict(r, |d| d.set(b"VendorKey".to_vec(), Object::Int(42))).unwrap();
    simplypdf_annot::set_style(&mut d, 0, 0, simplypdf_annot::StyleChange::new(Some([1.0, 0.0, 0.0]), None, Some(2.0), None), &meta).unwrap();
    let (_, dict) = annot(&d, 0, 0).unwrap();
    assert_eq!(dict.int(b"VendorKey"), Some(42));
    let ap = d.resolve(dict.get(b"AP").unwrap());
    let normal = d.resolve(ap.as_dict().unwrap().get(b"N").unwrap());
    let Object::Stream(stream) = normal.as_ref() else { panic!("appearance missing") };
    let stream = String::from_utf8(stream.decoded().unwrap()).unwrap();
    assert!(stream.contains("(10.000 m) Tj"), "{stream}");
    simplypdf_annot::move_annotation(&mut d, 0, 0, 50.0, 60.0, &meta).unwrap();
    assert_eq!(list(&d).measurements[0].points, vec![[50.0, 60.0], [53.0, 64.0]]);
    close(list(&d).measurements[0].reading.value, 10.0);
}
#[test]
fn rejects_invalid_geometry_and_unsupported_scales() {
    let mut d = fixture("", "", &[]);
    for points in [vec![[f64::NAN, 0.0], [2.0, 0.0]], vec![[0.0, 0.0]; 2], vec![[0.0, 0.0], [1e10, 0.0]]] {
        assert!(add(&mut d, &new(Kind::Distance, points), &Meta::default()).is_err());
    }
    assert!(add(&mut d, &new(Kind::Area, vec![[0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]]), &Meta::default()).is_err());
    assert!(Scale::new(f64::INFINITY, "m", 2).is_err());
    assert!(Scale::new(1.0, "m", 7).is_err());
    assert!(Scale::calibrate([0.0; 2], [0.0; 2], 1.0, "m", 2).is_err());
    let mut dict = Scale::default().dictionary().unwrap();
    dict.set(b"Subtype".to_vec(), Object::name("GEO"));
    assert!(Scale::read(&d, &Object::Dict(dict)).unwrap_err().to_string().contains("rectilinear"));
    assert!(set_scale(&mut d, 0, [0.0; 4], "bad", &Scale::default()).is_err());
}
#[test]
fn filled_open_triangle_snaps_to_closing_edge() {
    for (op, closed) in [("f", true), ("F", true), ("f*", true), ("B", true), ("B*", true), ("h f", true), ("S", false)] {
        let d = fixture(&format!("40 50 m 160 50 l 100 170 l {op}"), "", &[]);
        let paths = snap::geometry(&d, 0).unwrap();
        assert_eq!(paths.segments.len(), if closed { 3 } else { 2 }, "{op}");
        let hit = paths.snap([70.0, 110.0], 5.0, snap::SnapOptions::default()).unwrap();
        assert_eq!(hit.is_some(), closed, "{op}");
    }
}
#[test]
fn snap_paths_endpoints_midpoints_and_intersections() {
    let d = fixture("10 20 m 110 20 l S 60 0 m 60 80 l S 10 100 100 40 re S", "", &[]);
    let paths = snap::geometry(&d, 0).unwrap();
    assert_eq!(paths.segments.len(), 6);
    let opts = snap::SnapOptions::default();
    let hit = paths.snap([11.0, 20.0], 3.0, opts).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Endpoint);
    assert_eq!(hit.point, [10.0, 20.0]);
    let hit = paths.snap([60.0, 41.0], 3.0, opts).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Midpoint);
    assert_eq!(hit.point, [60.0, 40.0]);
    let hit = paths.snap([59.0, 21.0], 3.0, snap::SnapOptions { midpoints: false, ..opts }).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Intersection);
    assert_eq!(hit.point, [60.0, 20.0]);
    let hit = paths.snap([32.0, 22.0], 3.0, opts).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Path);
    assert_eq!(hit.point, [32.0, 20.0]);
    assert!(paths.snap([200.0, 200.0], 3.0, opts).unwrap().is_none());
    assert!(paths.snap([f64::NAN, 0.0], 3.0, opts).is_err());
}
#[test]
fn snap_intersection_rejects_overflow_and_never_returns_non_finite_points() {
    let huge = 1.0e308;
    assert!(snap::intersection([-huge, -huge], [huge, huge], [-huge, huge], [huge, -huge]).is_none());
    assert_eq!(snap::intersection([0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0]), Some([5.0, 5.0]),);
}

#[test]
fn snap_ignores_non_finite_candidates_and_keeps_valid_path_hits() {
    let mut geometry = snap::Geometry::default();
    geometry.endpoints.push([f64::NAN, 0.0]);
    geometry.midpoints.push([f64::INFINITY, 0.0]);
    geometry.segments.push([[0.0, 0.0], [10.0, 0.0]]);
    let hit = geometry.snap([5.0, 1.0], 2.0, snap::SnapOptions::default()).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Path);
    assert_eq!(hit.point, [5.0, 0.0]);
    assert!(hit.distance.is_finite());
}

#[test]
fn filled_open_subpath_offers_the_same_snap_edges_as_explicit_close() {
    let open = fixture("40 50 m 160 50 l 100 170 l f", "", &[]);
    let closed = fixture("40 50 m 160 50 l 100 170 l h f", "", &[]);
    let stroke = fixture("40 50 m 160 50 l 100 170 l S", "", &[]);
    let filled = snap::geometry(&open, 0).unwrap();
    let explicit = snap::geometry(&closed, 0).unwrap();
    let stroked = snap::geometry(&stroke, 0).unwrap();

    assert_eq!(filled.segments, explicit.segments);
    assert_eq!(filled.segments.len(), 3);
    assert_eq!(stroked.segments.len(), 2);
    let paths_only = snap::SnapOptions { endpoints: false, midpoints: false, intersections: false, paths: true };
    let hit = filled.snap([55.0, 80.0], 5.0, paths_only).unwrap().unwrap();
    assert_eq!(hit.kind, snap::SnapKind::Path);
    assert_eq!(hit.point, [55.0, 80.0]);
    assert!(stroked.snap([55.0, 80.0], 5.0, paths_only).unwrap().is_none());
}

#[test]
fn fills_close_all_open_subpaths_but_strokes_do_not() {
    let triangles = "0 0 m 20 0 l 10 20 l 40 0 m 60 0 l 50 20 l";
    for paint in ["f", "F", "f*", "B", "B*", "b", "b*"] {
        let doc = fixture(&format!("{triangles} {paint}"), "", &[]);
        let geometry = snap::geometry(&doc, 0).unwrap();
        assert_eq!(geometry.segments.len(), 6, "{paint}");
        assert!(geometry.segments.contains(&[[10.0, 20.0], [0.0, 0.0]]), "{paint}");
        assert!(geometry.segments.contains(&[[50.0, 20.0], [40.0, 0.0]]), "{paint}");
    }
    let stroked = fixture(&format!("{triangles} S"), "", &[]);
    assert_eq!(snap::geometry(&stroked, 0).unwrap().segments.len(), 4);
}

#[test]
fn nested_forms_transforms_curves_and_cycles_are_bounded() {
    let body = "0 0 m 10 0 l S 0 0 m 0 10 10 10 10 0 c S /Nested Do";
    let form = format!(
        "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Matrix [2 0 0 3 0 0] /Resources << /XObject << /Nested 5 0 R >> >> /Length {} >>\nstream\n{body}\nendstream",
        body.len()
    );
    let d = fixture("q 1 0 0 1 100 200 cm /Nested Do Q", "", &[&form]);
    let geometry = snap::geometry(&d, 0).unwrap();
    assert_eq!(geometry.segments[0], [[100.0, 200.0], [120.0, 200.0]]);
    assert!(geometry.endpoints.contains(&[120.0, 200.0]));
    assert!(geometry.midpoints.contains(&[110.0, 222.5]));
    assert!(geometry.segments.len() > 4 && geometry.segments.len() < 200);
    let d = fixture(&"0 0 m 1 1 l S ".repeat(20_001), "", &[]);
    assert!(snap::geometry(&d, 0).unwrap().truncated);
}
#[test]
fn measurement_csv_quotes_newlines_and_blocks_formula_cells() {
    let mut d = fixture("", "", &[]);
    let mut m = new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]);
    m.label = "=SUM(1,2)\n\"room\"".into();
    m.author = "  @cmd".into();
    add(&mut d, &m, &Meta::default()).unwrap();
    let csv = csv(&list(&d).measurements);
    assert!(csv.contains("\"'=SUM(1,2)\n\"\"room\"\"\""));
    assert!(csv.contains("\"'  @cmd\""));
    assert!(csv.starts_with("Page,Index,Type,Value"));
}

#[test]
fn csv_formula_cells_with_embedded_control_prefixes_are_escaped() {
    let mut d = fixture("", "", &[]);
    let mut m = new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]);
    m.label = "\u{2003}\u{0001}=2+2".into();
    m.author = "\n\t@SUM(A1:A9)".into();
    add(&mut d, &m, &Meta::default()).unwrap();
    let text = csv(&list(&d).measurements);
    assert!(text.contains("\"'\u{2003}\u{0001}=2+2\""));
    assert!(text.contains("\"'\n\t@SUM(A1:A9)\""));
}

#[test]
fn coordinates_roundtrip_for_crop_rotation_and_user_unit() {
    for rotation in [0, 90, 180, 270] {
        let d = fixture("", &format!("/UserUnit 2 /Rotate {rotation} /CropBox [10 20 210 320]"), &[]);
        for view in [[0.0, 0.0], [37.125, 81.375], [123.0, 175.0]] {
            let user = view_to_user(&d, 0, view).unwrap();
            let actual = user_to_view(&d, 0, user).unwrap();
            close(actual[0], view[0]);
            close(actual[1], view[1]);
        }
        let a = view_to_user(&d, 0, [10.0, 20.0]).unwrap();
        let b = view_to_user(&d, 0, [70.0, 100.0]).unwrap();
        let scale = scale_at(&d, 0, a).unwrap();
        close(reading(Kind::Distance, &[a, b], &scale).unwrap().value, 100.0 / 72.0);
    }
}

#[test]
fn scale_ratio_rejects_unrepresentable_page_and_real_distances() {
    let a = [0.0, 0.0];
    let b = [72.0, 0.0];
    assert!(Scale::ratio(a, b, f64::MAX, PageUnit::In, 1.0, "m", 2).is_err());
    assert!(Scale::ratio(a, b, 1.0, PageUnit::In, f64::MIN_POSITIVE, "m", 2).is_err());
}

#[test]
fn fallback_scale_rejects_invalid_units_per_point_with_or_without_viewports() {
    let mut doc = fixture("", "", &[]);
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(scale_at_or(&doc, 0, [10.0, 10.0], value, "m").is_err());
    }
    set_scale(&mut doc, 0, [0.0, 0.0, 100.0, 100.0], "detail", &Scale::default()).unwrap();
    assert!(scale_at_or(&doc, 0, [20.0, 20.0], f64::NAN, "m").is_err());
}

#[test]
fn vertical_multiplier_rejects_invalid_values_and_invalid_base_scales() {
    let base = Scale::new(1.0, "m", 2).unwrap();
    for value in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
        assert!(base.clone().with_vertical_multiplier([0.0, 0.0], [10.0, 0.0], value).is_err());
    }
    let invalid = Scale { x: f64::NAN, ..base };
    assert!(invalid.with_vertical_multiplier([0.0, 0.0], [10.0, 0.0], 1.0).is_err());
}

#[test]
fn zero_decimal_scale_uses_standard_rounding_format() {
    let d = fixture("", "", &[]);
    let scale = Scale::new(1.0, "m", 0).unwrap();
    let dict = scale.dictionary().unwrap();
    let first = dict.get(b"D").unwrap().as_array().unwrap()[0].as_dict().unwrap();
    assert_eq!(first.name(b"F"), Some(&b"R"[..]));
    assert_eq!(Scale::read(&d, &Object::Dict(dict)).unwrap(), scale);
}

#[test]
fn imported_measurement_appearance_is_not_silently_replaced() {
    let mut d = fixture("", "", &[]);
    add(&mut d, &new(Kind::Distance, vec![[10.0, 20.0], [40.0, 60.0]]), &Meta::default()).unwrap();
    let (r, dict) = annot(&d, 0, 0).unwrap();
    let original = dict.get(b"AP").unwrap().clone();
    d.update_dict(r, |d| {
        d.remove(b"PCMeasureValue");
    })
    .unwrap();
    assert!(simplypdf_annot::set_appearance(&mut d, r).is_err());
    assert_eq!(annot(&d, 0, 0).unwrap().1.get(b"AP"), Some(&original));
    close(list(&d).measurements[0].reading.value, 100.0);
}

#[test]
fn degenerate_and_dense_paths_keep_snap_targets_bounded() {
    // Rejected (zero-length) segments record no endpoints or midpoints at all.
    let d = fixture(&"0 0 0 0 re f ".repeat(100_000), "", &[]);
    let g = snap::geometry(&d, 0).unwrap();
    assert!(g.segments.is_empty() && g.endpoints.is_empty() && g.midpoints.is_empty(), "{} {}", g.endpoints.len(), g.midpoints.len());
    // Every paint drains into the page geometry; the page-wide target cap still holds.
    let d = fixture(&"0 0 1 1 re f ".repeat(30_000), "", &[]);
    let g = snap::geometry(&d, 0).unwrap();
    assert!(g.truncated);
    assert!(g.endpoints.len() + g.midpoints.len() <= 40_000 + 12, "{}", g.endpoints.len() + g.midpoints.len());
    assert!(g.segments.len() <= 20_000 + 4);
    // Unpainted curves and lines are capped too.
    let d = fixture(&"0 0 m 5 9 1 9 7 0 c 0 3 l ".repeat(30_000), "", &[]);
    let g = snap::geometry(&d, 0).unwrap();
    assert!(g.truncated && g.endpoints.is_empty());
}
#[test]
fn deep_graphics_state_and_unreadable_streams_are_skipped_not_fatal() {
    let d = fixture(&format!("0 0 m 10 0 l S {}", "q ".repeat(300)), "", &[]);
    let g = snap::geometry(&d, 0).unwrap();
    assert!(g.truncated);
    assert_eq!(g.segments.len(), 1);
    // An unsupported filter cannot be decoded at all (corrupt Flate is decoded tolerantly).
    let broken = "<< /Length 10 /Filter /NoSuchDecode >>\nstream\nnot-zlib!!\nendstream";
    let d = fixture_with("[4 0 R 5 0 R]", "0 0 m 10 0 l S", "", &[broken]);
    let g = snap::geometry(&d, 0).unwrap();
    assert_eq!(g.unreadable, 1);
    assert_eq!(g.segments.len(), 1);
    let d = fixture_with("5 0 R", "", "", &[broken]);
    assert_eq!(snap::geometry(&d, 0).unwrap().unreadable, 1);
}
#[test]
fn unsupported_measurements_are_reported_not_fatal() {
    let mut d = fixture("", "", &[]);
    add(&mut d, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta::default()).unwrap();
    add(&mut d, &new(Kind::Distance, vec![[10.0, 0.0], [13.0, 4.0]]), &Meta::default()).unwrap();
    // An imported compound feet-and-inches format (two NumberFormat dictionaries).
    let (r, _) = annot(&d, 0, 1).unwrap();
    let format = |unit: &str, c: f64| {
        let mut f = Dict::new();
        f.set(b"Type".to_vec(), Object::name("NumberFormat"));
        f.set(b"U".to_vec(), PdfString::text(unit));
        f.set(b"C".to_vec(), Object::Real(c));
        Object::Dict(f)
    };
    d.update_dict(r, |a| {
        let mut m = Scale::default().dictionary().unwrap();
        m.set(b"D".to_vec(), Object::Array(vec![format("ft", 1.0 / 864.0), format("in", 12.0)]));
        a.set(b"Measure".to_vec(), Object::Dict(m));
    })
    .unwrap();
    let listing = list(&d);
    assert_eq!(listing.measurements.len(), 1);
    assert_eq!(listing.unsupported.len(), 1);
    assert_eq!((listing.unsupported[0].page, listing.unsupported[0].index), (0, 1));
    assert!(listing.unsupported[0].reason.contains("compound"), "{}", listing.unsupported[0].reason);
    // Invalid geometry on an imported annotation is reported the same way.
    let (r, _) = annot(&d, 0, 0).unwrap();
    d.update_dict(r, |a| a.set(b"L".to_vec(), nums([0.0, 0.0, f64::NAN, 1.0]))).unwrap();
    let listing = list(&d);
    assert!(listing.measurements.is_empty());
    assert_eq!(listing.unsupported.len(), 2);
}
#[test]
fn non_ascii_units_roundtrip_and_render_in_win_ansi() {
    let mut d = fixture("", "", &[]);
    let mut m = new(Kind::Area, vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]]);
    m.scale = Scale { area_unit: "m²".into(), ..Scale::new(2.0, "m", 1).unwrap() };
    add(&mut d, &m, &Meta::default()).unwrap();
    let bytes = write_full(&d, &SaveOptions::default()).unwrap();
    let d = Document::open(Arc::new(bytes)).unwrap();
    let listing = list(&d);
    assert!(listing.unsupported.is_empty(), "{:?}", listing.unsupported);
    assert_eq!(listing.measurements[0].scale.area_unit, "m²");
    assert_eq!(listing.measurements[0].reading.label, "24.0 m²");
    let (_, dict) = annot(&d, 0, 0).unwrap();
    let ap = d.resolve(dict.get(b"AP").unwrap());
    let normal = d.resolve(ap.as_dict().unwrap().get(b"N").unwrap());
    let Object::Stream(stream) = normal.as_ref() else { panic!("appearance missing") };
    let data = stream.decoded().unwrap();
    // "²" is WinAnsi 0xB2, written as a raw byte rather than a UTF-8 replacement character.
    assert!(data.windows(5).any(|w| w == b"0 m\xb2)"), "{}", String::from_utf8_lossy(&data));
    assert!(!data.windows(3).any(|w| w == "\u{fffd}".as_bytes()));
    assert!(Scale::new(1.0, "m\n", 2).is_err());
    assert!(Scale::new(1.0, &"x".repeat(25), 2).is_err());
}
#[test]
fn closed_polygon_with_repeated_first_vertex_is_not_self_intersecting() {
    let mut d = fixture("", "", &[]);
    let points = vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0], [0.0, 4.0], [0.0, 0.0]];
    add(&mut d, &new(Kind::Area, points.clone()), &Meta::default()).unwrap();
    let listing = list(&d);
    assert!(listing.unsupported.is_empty(), "{:?}", listing.unsupported);
    close(listing.measurements[0].reading.value, 48.0);
    assert_eq!(listing.measurements[0].points, points);
    // A closing duplicate doesn't turn too few vertices into a polygon.
    assert!(add(&mut d, &new(Kind::Area, vec![[0.0, 0.0], [3.0, 0.0], [0.0, 0.0]]), &Meta::default()).is_err());
}
#[test]
fn indirect_viewport_array_stays_indirect() {
    let mut d = fixture("", "/VP 5 0 R", &["[]"]);
    set_scale(&mut d, 0, [0.0, 0.0, 100.0, 100.0], "plan", &Scale::new(1.0, "m", 2).unwrap()).unwrap();
    let page = crate::page(&d, 0).unwrap();
    let r = page.dict.get(b"VP").and_then(Object::as_ref).expect("VP stays a reference");
    assert_eq!(d.get(r).as_array().map(Vec::len), Some(1));
    close(scale_at(&d, 0, [50.0, 50.0]).unwrap().x, 1.0);
}

#[test]
fn user_unit_is_read_as_acrobat_reads_it() {
    // Values below 1 and values that aren't numbers count as 1, values over 75,000 as 75,000.
    for (attrs, unit) in [("/UserUnit 0", 1.0), ("/UserUnit 0.5", 1.0), ("/UserUnit (2)", 1.0), ("/UserUnit 100000", 75_000.0)] {
        let d = fixture("", attrs, &[]);
        close(scale_at(&d, 0, [50.0, 50.0]).unwrap().x, unit / 72.0);
        let user = view_to_user(&d, 0, [36.0, 72.0]).unwrap();
        let view = user_to_view(&d, 0, user).unwrap();
        close(view[0], 36.0);
        close(view[1], 72.0);
    }
}

#[test]
fn a_scale_ratio_converts_its_page_side_to_points() {
    // #2752: a plan drawn at 1:50 is "1 mm = 50 mm", so a line 10 mm long on the page is 500 mm.
    // The page side used to be points: 1 pt = 50 mm read the line as 1417 mm (50 × 72 / 25.4).
    let mm = 72.0 / 25.4;
    let line = [[20.0, 30.0], [20.0 + 10.0 * mm, 30.0]];
    let scale = Scale::ratio([0.0, 0.0], [1.0, 0.0], 1.0, PageUnit::Mm, 50.0, "mm", 2).unwrap();
    close(reading(Kind::Distance, &line, &scale).unwrap().value, 500.0);
    assert_eq!(reading(Kind::Distance, &line, &scale).unwrap().label, "500.00 mm");
    assert_eq!(scale.ratio, "1 mm = 50 mm");
    // The PDF stores the factors per point (ISO 32000-2 §12.9): X converts user units to mm.
    let dict = scale.dictionary().unwrap();
    let x = dict.get(b"X").unwrap().as_array().unwrap()[0].as_dict().unwrap();
    close(x.get(b"C").and_then(Object::as_f64).unwrap(), 50.0 / mm);
    assert_eq!(Scale::read(&fixture("", "", &[]), &Object::Dict(dict)).unwrap(), scale);
    // Every page unit converts: one of it on the page is one metre.
    for (unit, points) in [(PageUnit::Pt, 1.0), (PageUnit::In, 72.0), (PageUnit::Mm, mm), (PageUnit::Cm, 10.0 * mm)] {
        assert_eq!(PageUnit::from_label(unit.label()), Some(unit));
        let scale = Scale::ratio([0.0, 0.0], [1.0, 0.0], 2.0, unit, 2.0, "m", 3).unwrap();
        close(reading(Kind::Distance, &[[0.0, 0.0], [0.0, 3.0 * points]], &scale).unwrap().value, 3.0);
        assert_eq!(scale.ratio, format!("2 {} = 2 m", unit.label()));
    }
    assert_eq!(PageUnit::from_label("ft"), None);
    // On a UserUnit 2 page one display point spans half a user unit; the ratio still holds on screen.
    let mut d = fixture("", "/UserUnit 2", &[]);
    let (a, b) = (view_to_user(&d, 0, [0.0, 0.0]).unwrap(), view_to_user(&d, 0, [1.0, 0.0]).unwrap());
    let scale = Scale::ratio(a, b, 1.0, PageUnit::Cm, 0.5, "m", 2).unwrap();
    let ends = [view_to_user(&d, 0, [10.0, 10.0]).unwrap(), view_to_user(&d, 0, [10.0 + 4.0 * 10.0 * mm, 10.0]).unwrap()];
    close(reading(Kind::Distance, &ends, &scale).unwrap().value, 2.0);
    // Saved and reopened, the viewport keeps the factors and the ratio as written.
    set_scale(&mut d, 0, [0.0, 0.0, 612.0, 792.0], "plan", &scale).unwrap();
    let d = Document::open(Arc::new(write_full(&d, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(scale_at(&d, 0, ends[0]).unwrap(), scale);
    // Points per unit keep meaning points, and both sides must be finite and positive.
    assert_eq!(Scale::calibrate([0.0, 0.0], [1.0, 0.0], 50.0, "mm", 2).unwrap().ratio, "1 pt = 50 mm");
    for (page, real) in [(0.0, 1.0), (-1.0, 1.0), (f64::NAN, 1.0), (f64::INFINITY, 1.0), (1.0, 0.0), (1.0, f64::NAN), (1e-300, 1e300)] {
        assert!(Scale::ratio([0.0, 0.0], [1.0, 0.0], page, PageUnit::Mm, real, "mm", 2).is_err(), "{page} {real}");
    }
}
/// A content stream reads its `/XObject` resources once, not again (as a copy of a direct
/// dictionary) for every `Do`.
#[test]
fn xobject_resources_are_read_once_per_stream() {
    let d = fixture(&"/Missing Do\n".repeat(10_000), "", &[]);
    snap::XOBJECT_DICT_READS.with(|c| c.set(0));
    let paths = snap::geometry(&d, 0).unwrap();
    assert!(paths.segments.is_empty());
    let reads = snap::XOBJECT_DICT_READS.with(std::cell::Cell::get);
    assert!(reads <= 1, "{reads} reads of the page's XObject resources");
}
/// Finding the scale under a point reads only well-formed viewport boxes, and only as many
/// viewports as a page can be given, however many a file lists or however long their boxes.
#[test]
fn scale_lookup_reads_viewports_within_bounds() {
    let vp = vec!["5 0 R"; 5_000].join(" ");
    let long_box = vec!["0"; 2_000].join(" ");
    let d = fixture("", &format!("/VP [{vp}]"), &["<< /Type /Viewport /BBox 6 0 R >>", &format!("[{long_box}]")]);
    VIEWPORT_NUMBERS_READ.with(|c| c.set(0));
    let scale = scale_at(&d, 0, [10.0, 10.0]).unwrap();
    assert_eq!(scale.unit, "in");
    let read = VIEWPORT_NUMBERS_READ.with(std::cell::Cell::get);
    assert!(read <= 4 * 1024, "{read} viewport numbers read");
}

#[test]
fn listing_skips_repeated_refs_and_caps_what_it_keeps() {
    let mut d = fixture("", "", &[]);
    let points: Vec<Point> = (0..MAX_POINTS).map(|i| [i as f64 * 0.1, 0.0]).collect();
    add(&mut d, &new(Kind::Perimeter, points), &Meta::default()).unwrap();
    let (r, mut annotation) = annot(&d, 0, 0).unwrap();
    let page = simplypdf_model::pages(&d)[0].obj;
    let set_annots = |d: &mut Document, list: Vec<Object>| d.update_dict(page, |p| p.set(b"Annots".to_vec(), Object::Array(list))).unwrap();
    // One annotation referenced 1000 times is one measurement.
    set_annots(&mut d, vec![Object::Ref(r); 1000]);
    assert_eq!(list(&d).measurements.len(), 1);
    // Many small annotations sharing one 2048-point vertex array stop at the retained budget.
    let vertices = d.add(annotation.get(b"Vertices").unwrap().clone());
    annotation.set(b"Vertices".to_vec(), Object::Ref(vertices));
    set_annots(&mut d, vec![Object::Dict(annotation); 1200]);
    let listing = list(&d);
    assert!(listing.truncated);
    assert!(listing.measurements.iter().map(retained).sum::<usize>() <= MAX_LISTED_BYTES);
    assert!(!listing.measurements.is_empty());
}
#[test]
fn a_stream_over_the_byte_budget_uses_it_up_once() {
    // 50 references to one Flate stream that inflates past the 16 MiB budget decode once.
    let big = simplypdf_cos::Stream::flate(Dict::new(), &vec![b' '; 17 << 20]);
    let hex: String = big.raw.iter().map(|b| format!("{b:02x}")).collect();
    let bomb = String::from_utf8(simplypdf_testkit::stream_obj("/Filter [/ASCIIHexDecode /FlateDecode]", hex)).unwrap();
    let contents = format!("[4 0 R{}]", " 5 0 R".repeat(50));
    let d = fixture_with(&contents, "0 0 m 10 0 l S", "", &[bomb.as_str()]);
    let g = snap::geometry(&d, 0).unwrap();
    assert_eq!(g.unreadable, 1);
    assert!(g.truncated);
    assert_eq!(g.segments.len(), 1, "the parts before it still snap");
}

#[test]
fn scale_ratio_preserves_integer_trailing_zeroes() {
    for (page, real, expected) in [(10.0, 1000.0, "10 in = 1000 ft"), (1.25, 50.0, "1.25 in = 50 ft")] {
        let scale = Scale::ratio([0.0, 0.0], [72.0 * page, 0.0], page, PageUnit::In, real, "ft", 2).unwrap();
        assert_eq!(scale.ratio, expected);
    }
    for (number, expected) in [(10.0, "10"), (1000.0, "1000"), (1.25, "1.25"), (0.125, "0.125")] {
        assert_eq!(ratio_number(number), expected);
    }
    let scale = Scale::new(1.0, "ft", 2).unwrap().with_vertical_multiplier([0.0, 0.0], [1.0, 0.0], 10.0).unwrap();
    assert!(scale.ratio.contains("vertical × 10)"), "{}", scale.ratio);
}

#[test]
fn csv_escapes_formula_prefixes_after_leading_control_characters() {
    let mut d = fixture("", "", &[]);
    let mut m = new(Kind::Distance, vec![[0.0, 0.0], [72.0, 0.0]]);
    m.label = "\u{0001}=HYPERLINK(\"https://example.test\")".into();
    add(&mut d, &m, &Meta { date: None, id: "csv-safe".into() }).unwrap();
    let output = csv(&list(&d).measurements);
    assert!(output.contains("\"'\u{0001}=HYPERLINK"), "control-prefixed formula must be escaped: {output:?}");
}

#[test]
fn transformed_view_coordinates_remain_within_measurement_bounds() {
    let doc = fixture("", "/UserUnit 2 /CropBox [0 0 612 792]", &[]);
    let origin = user_to_view(&doc, 0, [10.0, 20.0]).unwrap();
    assert!(origin.iter().all(|value| value.is_finite() && value.abs() <= MAX_COORD));
    // A finite PDF user-space point may exceed the supported geometry bounds
    // after the page's UserUnit transform. Do not return an unusable view point.
    assert!(user_to_view(&doc, 0, [MAX_COORD, MAX_COORD]).is_err());
}

#[test]
fn csv_escapes_formula_prefixes_after_unicode_bom() {
    let mut d = fixture("", "", &[]);
    let mut m = new(Kind::Distance, vec![[0.0, 0.0], [72.0, 0.0]]);
    m.label = "\u{feff}=HYPERLINK(\"https://example.test\")".into();
    add(&mut d, &m, &Meta { date: None, id: "csv-bom".into() }).unwrap();
    let output = csv(&list(&d).measurements);
    // PDF text round-tripping removes the BOM; the CSV cell must still be safe.
    assert!(output.contains("\"\'=HYPERLINK"), "BOM-prefixed formula must be escaped: {output:?}");
}

#[test]
fn csv_escapes_formulas_after_invisible_unicode_prefixes() {
    let mut d = fixture("", "", &[]);
    let m = new(Kind::Distance, vec![[0.0, 0.0], [72.0, 0.0]]);
    add(&mut d, &m, &Meta { date: None, id: "csv-invisible".into() }).unwrap();
    for prefix in ["\u{200b}", "\u{200c}", "\u{200d}", "\u{2060}", "\u{feff}", "\u{00ad}", "\u{034f}", "\u{061c}", "\u{180e}"] {
        let mut measurements = list(&d).measurements;
        measurements[0].label = format!("{prefix}=HYPERLINK(\"https://example.test\")");
        let output = csv(&measurements);
        assert!(output.contains(&format!("\"'{prefix}=HYPERLINK")), "invisible prefix {prefix:?} must be escaped: {output:?}");
    }
}

#[test]
fn csv_escapes_formulas_after_invisible_math_operators() {
    let mut d = fixture("", "", &[]);
    let m = new(Kind::Distance, vec![[0.0, 0.0], [72.0, 0.0]]);
    add(&mut d, &m, &Meta { date: None, id: "csv-math-invisible".into() }).unwrap();
    for prefix in ["\u{2061}", "\u{2062}", "\u{2063}", "\u{2064}"] {
        let mut measurements = list(&d).measurements;
        measurements[0].label = format!("{prefix}=HYPERLINK(\"https://example.test\")");
        let output = csv(&measurements);
        assert!(output.contains(&format!("\"'{prefix}=HYPERLINK")), "invisible math prefix {prefix:?} must be escaped: {output:?}");
    }
}

#[test]
fn csv_escapes_formulas_after_bidi_formatting_marks() {
    let mut d = fixture("", "", &[]);
    let m = new(Kind::Distance, vec![[0.0, 0.0], [72.0, 0.0]]);
    add(&mut d, &m, &Meta { date: None, id: "csv-bidi".into() }).unwrap();
    for prefix in ["\u{200e}", "\u{200f}", "\u{202a}", "\u{202b}", "\u{202c}", "\u{202d}", "\u{202e}", "\u{2066}", "\u{2067}", "\u{2068}", "\u{2069}"]
    {
        let mut measurements = list(&d).measurements;
        measurements[0].label = format!("{prefix}=HYPERLINK(\"https://example.test\")");
        let output = csv(&measurements);
        assert!(output.contains(&format!("\"'{prefix}=HYPERLINK")), "bidi prefix {prefix:?} must be escaped: {output:?}");
    }
}

#[test]
fn normalize_ids_avoids_unrelated_annotation_ids() {
    let mut doc = fixture("", "/Annots [5 0 R]", &["<< /Type /Annot /Subtype /Text /NM (simplypdf-measure-1) /Rect [0 0 20 20] >>"]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "".into() }).unwrap();
    assert_eq!(normalize_ids(&mut doc).unwrap(), 1);
    assert_eq!(list(&doc).measurements[0].id, "simplypdf-measure-2");
    assert_eq!(normalize_ids(&mut doc).unwrap(), 0);
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(list(&reopened).measurements[0].id, "simplypdf-measure-2");
}

#[test]
fn normalize_ids_reserves_nonmeasurement_ids_across_pages() {
    let mut doc = fixture("", "/Annots [5 0 R]", &["<< /Type /Annot /Subtype /Text /NM (simplypdf-measure-1) /Rect [0 0 20 20] >>"]);
    for id in ["", "simplypdf-measure-2", ""] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert_eq!(normalize_ids(&mut doc).unwrap(), 2);
    assert_eq!(
        list(&doc).measurements.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["simplypdf-measure-3", "simplypdf-measure-2", "simplypdf-measure-4"]
    );
}

#[test]
fn checked_csv_requires_persistent_unique_ids_and_complete_scan() {
    let mut doc = fixture("", "", &[]);
    for id in ["duplicate", "duplicate", ""] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let listing = list(&doc);
    assert!(csv_checked(&listing).is_err());
    assert_eq!(normalize_ids(&mut doc).unwrap(), 2);
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    let listing = list(&reopened);
    let output = csv_checked(&listing).unwrap();
    assert_eq!(output.trim_end().split("\r\n").count(), 4);
    for measurement in &listing.measurements {
        assert!(output.contains(&format!("\"{}\"", measurement.id)));
    }
    let mut incomplete = listing.clone();
    incomplete.truncated = true;
    assert!(csv_checked(&incomplete).is_err());
    incomplete.truncated = false;
    incomplete.unsupported.push(Unsupported { page: 0, index: 0, reason: "invalid imported measurement".into() });
    assert!(csv_checked(&incomplete).is_ok());
}

#[test]
fn prepare_export_migrates_legacy_ids_and_is_idempotent_after_reopen() {
    let mut doc = fixture("", "", &[]);
    for id in ["legacy", "legacy", ""] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let first = prepare_export(&mut doc).unwrap();
    assert_eq!(first.measurements.len(), 3);
    assert_eq!(first.measurements[0].id, "legacy");
    assert!(first.measurements.iter().all(|m| !m.id.is_empty()));
    let mut reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    let second = prepare_export(&mut reopened).unwrap();
    assert_eq!(first.measurements.iter().map(|m| &m.id).collect::<Vec<_>>(), second.measurements.iter().map(|m| &m.id).collect::<Vec<_>>());
    assert_eq!(normalize_ids(&mut reopened).unwrap(), 0);
}

#[test]
fn migration_change_count_distinguishes_legacy_and_persisted_snapshots() {
    let mut doc = fixture("", "", &[]);
    for id in ["", "same", "same"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let (listing, changes) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changes, 2);
    assert_eq!(listing.measurements.len(), 3);
    let (_, changes) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changes, 0);
}

#[test]
fn checked_exports_reject_invalid_numeric_measurements() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "valid".into() }).unwrap();
    let mut listing = list(&doc);
    assert_eq!(listing.measurements.len(), 1);
    listing.measurements[0].reading.value = f64::NAN;
    assert!(csv_checked(&listing).is_err());
    listing.measurements[0].reading.value = f64::INFINITY;
    assert!(csv_checked(&listing).is_err());
    listing.measurements[0].reading.value = -1.0;
    assert!(csv_checked(&listing).is_err());
    listing.measurements[0].reading.value = 5.0;
    assert!(csv_checked(&listing).is_ok());
}

#[test]
fn snapshot_fingerprint_is_stable_and_changes_with_measurement_edits() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "row-1".into() }).unwrap();
    let first = list(&doc);
    let token = snapshot_fingerprint(&first).unwrap();
    assert_eq!(snapshot_fingerprint(&first).unwrap(), token);
    assert!(token.starts_with(&format!("v{}-", TAKEOFF_SCHEMA_VERSION)));
    let mut edited = first.clone();
    edited.measurements[0].label.push_str(" changed");
    assert_ne!(snapshot_fingerprint(&edited).unwrap(), token);
    edited.truncated = true;
    assert!(snapshot_fingerprint(&edited).is_err());
}

#[test]
fn refresh_comparison_requires_first_publication_and_detects_changes() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "refresh-1".into() }).unwrap();
    let listing = list(&doc);
    let published = snapshot_fingerprint(&listing).unwrap();
    assert!(snapshot_needs_refresh(&listing, None).unwrap());
    assert!(!snapshot_needs_refresh(&listing, Some(&published)).unwrap());
    let mut changed = listing.clone();
    changed.measurements[0].label.push_str(" updated");
    assert!(snapshot_needs_refresh(&changed, Some(&published)).unwrap());
    changed.truncated = true;
    assert!(snapshot_needs_refresh(&changed, Some(&published)).is_err());
}

#[test]
fn refresh_tokens_reject_empty_and_stale_versions_without_skipping_validation() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "refresh-2".into() }).unwrap();
    let listing = list(&doc);
    assert!(snapshot_needs_refresh(&listing, Some("")).unwrap());
    assert!(snapshot_needs_refresh(&listing, Some("v0-old")).unwrap());
    let mut invalid = listing.clone();
    invalid.measurements[0].id.clear();
    assert!(snapshot_needs_refresh(&invalid, None).is_err());
    assert!(snapshot_needs_refresh(&invalid, Some("")).is_err());
}

#[test]
fn snapshot_fingerprint_tracks_unsupported_imported_annotations() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "row-1".into() }).unwrap();
    let listing = list(&doc);
    let original = snapshot_fingerprint(&listing).unwrap();
    let mut changed = listing.clone();
    changed.unsupported.push(Unsupported { page: 0, index: 3, reason: "unrecognized annotation".into() });
    let with_unsupported = snapshot_fingerprint(&changed).unwrap();
    assert_ne!(original, with_unsupported);
    assert!(snapshot_needs_refresh(&changed, Some(&original)).unwrap());
    changed.unsupported[0].reason = "annotation repaired".into();
    assert_ne!(snapshot_fingerprint(&changed).unwrap(), with_unsupported);
    assert_eq!(snapshot_fingerprint(&changed).unwrap(), snapshot_fingerprint(&changed).unwrap());
}

#[test]
fn normalize_ids_repairs_collisions_with_other_annotation_types() {
    let mut doc = fixture("", "/Annots [5 0 R]", &["<< /Type /Annot /Subtype /Text /Rect [0 0 20 20] /NM (shared) >>"]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "shared".into() }).unwrap();
    assert_eq!(list(&doc).measurements[0].id, "shared");
    assert_eq!(normalize_ids(&mut doc).unwrap(), 1);
    let updated = list(&doc);
    assert_ne!(updated.measurements[0].id, "shared");
    assert_eq!(normalize_ids(&mut doc).unwrap(), 0);
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(list(&reopened).measurements[0].id, updated.measurements[0].id);
    assert!(csv_checked(&list(&reopened)).is_ok());
}

#[test]
fn pending_id_repairs_previews_collisions_without_mutating_document() {
    let mut doc = fixture("", "/Annots [5 0 R]", &["<< /Type /Annot /Subtype /Text /Rect [0 0 20 20] /NM (shared) >>"]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "shared".into() }).unwrap();
    assert_eq!(pending_id_repairs(&doc).unwrap(), 1);
    assert_eq!(list(&doc).measurements[0].id, "shared");
    assert_eq!(normalize_ids(&mut doc).unwrap(), 1);
    assert_eq!(pending_id_repairs(&doc).unwrap(), 0);
}

#[test]
fn snapshot_status_reports_counts_and_publication_changes() {
    let listing = Listing::default();
    let first = snapshot_status(&listing, None).unwrap();
    assert_eq!(first.schema_version, TAKEOFF_SCHEMA_VERSION);
    assert_eq!(first.measurement_count, 0);
    assert_eq!(first.unsupported_count, 0);
    assert!(first.needs_refresh);
    let unchanged = snapshot_status(&listing, Some(&first.fingerprint)).unwrap();
    assert!(!unchanged.needs_refresh);
    assert_eq!(unchanged.fingerprint, first.fingerprint);
    let mut incomplete = listing.clone();
    incomplete.truncated = true;
    assert!(snapshot_status(&incomplete, None).is_err());
}

#[test]
fn publication_state_distinguishes_unpublished_current_stale_and_incompatible() {
    let listing = Listing::default();
    let initial = snapshot_status(&listing, None).unwrap();
    assert_eq!(initial.publication_state, PublicationState::Unpublished);
    assert!(initial.needs_refresh);
    let current = snapshot_status(&listing, Some(&initial.fingerprint)).unwrap();
    assert_eq!(current.publication_state, PublicationState::Current);
    assert!(!current.needs_refresh);
    let stale = format!("v{TAKEOFF_SCHEMA_VERSION}-0000000000000000");
    assert_eq!(snapshot_status(&listing, Some(&stale)).unwrap().publication_state, PublicationState::Stale);
    assert_eq!(snapshot_status(&listing, Some("v0-0000000000000000")).unwrap().publication_state, PublicationState::IncompatibleSchema);
    assert_eq!(snapshot_status(&listing, Some("")).unwrap().publication_state, PublicationState::IncompatibleSchema);
}

#[test]
fn publication_state_rejects_malformed_same_version_tokens() {
    let listing = Listing::default();
    let prefix = format!("v{TAKEOFF_SCHEMA_VERSION}-");
    for token in [
        prefix.to_string(),
        format!("{prefix}1234"),
        format!("{prefix}00000000000000000"),
        format!("{prefix}000000000000000g"),
        format!("{prefix}000000000000000A"),
        format!("{prefix}0000000000000000-extra"),
    ] {
        let status = snapshot_status(&listing, Some(&token)).unwrap();
        assert_eq!(status.publication_state, PublicationState::IncompatibleSchema, "{token}");
        assert!(status.needs_refresh);
    }
    let stale = format!("{prefix}0000000000000000");
    assert_eq!(snapshot_status(&listing, Some(&stale)).unwrap().publication_state, PublicationState::Stale);
}

#[test]
fn malformed_row_ids_are_repaired_before_export_and_persist() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "bad\nkey".into() }).unwrap();
    let original = list(&doc);
    assert_eq!(original.measurements[0].id, "bad\nkey");
    assert!(csv_checked(&original).is_err());
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 1);
    assert!(valid_row_id(&listing.measurements[0].id));
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(list(&reopened).measurements[0].id, listing.measurements[0].id);
    assert_eq!(pending_id_repairs(&reopened).unwrap(), 0);
    assert!(csv_checked(&list(&reopened)).is_ok());
}

#[test]
fn invisible_row_ids_are_repaired_without_changing_visible_unicode_ids() {
    let mut doc = fixture("", "", &[]);
    for id in ["row\u{200b}1", "\u{feff}", "row\u{202e}2", "測量-1"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert!(csv_checked(&list(&doc)).is_err());
    assert_eq!(normalize_ids(&mut doc).unwrap(), 3);
    let listing = list(&doc);
    assert_eq!(listing.measurements[3].id, "測量-1");
    assert!(csv_checked(&listing).is_ok());
    assert_eq!(normalize_ids(&mut doc).unwrap(), 0);
}

#[test]
fn shared_measurement_reference_keeps_persistent_identity() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "shared-row".into() }).unwrap();
    let page = simplypdf_model::pages(&doc)[0].obj;
    let p = simplypdf_model::pages(&doc);
    let mut entries = doc.resolve(p[0].dict.get(b"Annots").unwrap()).as_array().unwrap().clone();
    entries.push(entries[0].clone());
    doc.update_dict(page, |p| p.set(b"Annots".to_vec(), Object::Array(entries))).unwrap();
    assert_eq!(list(&doc).measurements.len(), 1);
    assert_eq!(normalize_ids(&mut doc).unwrap(), 0);
    assert_eq!(list(&doc).measurements[0].id, "shared-row");
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(pending_id_repairs(&reopened).unwrap(), 0);
    assert_eq!(list(&reopened).measurements[0].id, "shared-row");
}

#[test]
fn shared_legacy_measurement_is_repaired_once_before_export() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "".into() }).unwrap();
    let page = simplypdf_model::pages(&doc)[0].obj;
    let pages = simplypdf_model::pages(&doc);
    let mut entries = doc.resolve(pages[0].dict.get(b"Annots").unwrap()).as_array().unwrap().clone();
    entries.push(entries[0].clone());
    doc.update_dict(page, |p| p.set(b"Annots".to_vec(), Object::Array(entries))).unwrap();
    let (listing, changes) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changes, 1);
    assert_eq!(listing.measurements.len(), 1);
    let id = listing.measurements[0].id.clone();
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(pending_id_repairs(&reopened).unwrap(), 0);
    assert_eq!(list(&reopened).measurements[0].id, id);
}

#[test]
fn spreadsheet_ambiguous_row_ids_are_migrated_before_publication() {
    let mut doc = fixture("", "", &[]);
    for id in ["=row", "'=row", " +row", "-row", "@row", "safe-row"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert!(csv_checked(&list(&doc)).is_err());
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 5);
    assert_eq!(listing.measurements[5].id, "safe-row");
    assert!(csv_checked(&listing).is_ok());
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(pending_id_repairs(&reopened).unwrap(), 0);
    assert_eq!(csv_checked(&list(&reopened)).unwrap(), csv_checked(&listing).unwrap());
}

#[test]
fn outer_whitespace_row_keys_are_migrated_before_export() {
    let mut doc = fixture("", "", &[]);
    for id in [" row", "row ", "row", "internal space"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert!(csv_checked(&list(&doc)).is_err());
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 2);
    assert_eq!(listing.measurements[2].id, "row");
    assert_eq!(listing.measurements[3].id, "internal space");
    assert!(csv_checked(&listing).is_ok());
    assert_eq!(pending_id_repairs(&doc).unwrap(), 0);
}

#[test]
fn additional_invisible_formatting_keys_are_migrated() {
    let mut doc = fixture("", "", &[]);
    for id in ["row\u{00ad}1", "row\u{034f}2", "row\u{061c}3", "row\u{180e}4", "visible-row"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    assert!(csv_checked(&list(&doc)).is_err());
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 4);
    assert_eq!(listing.measurements[4].id, "visible-row");
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    assert_eq!(pending_id_repairs(&reopened).unwrap(), 0);
    assert_eq!(csv_checked(&list(&reopened)).unwrap(), csv_checked(&listing).unwrap());
}

#[test]
fn imported_mixed_axis_units_are_reported_without_rewriting_identity() {
    let doc = fixture(
        "",
        "/Annots [5 0 R]",
        &[
            "<< /Type /Annot /Subtype /Line /IT /LineDimension /NM (legacy-axis) /L [0 0 3 4] /Measure << /Subtype /RL /X [<< /U (m) /C 2 >>] /Y [<< /U (ft) /C 3 >>] /CYX 1 /D [<< /U (m) /C 1 >>] /A [<< /U (m2) /C 1 >>] >> >>",
        ],
    );
    let listing = list(&doc);
    assert!(listing.measurements.is_empty());
    assert_eq!(listing.unsupported.len(), 1);
    assert!(listing.unsupported[0].reason.contains("different coordinate axis units"));
    let mut candidate = doc.clone();
    assert_eq!(normalize_ids(&mut candidate).unwrap(), 0);
    assert_eq!(text(&annot(&candidate, 0, 0).unwrap().1, b"NM"), "legacy-axis");
}

#[test]
fn snapshot_refresh_detects_visibility_changes_without_changing_row_identity() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "visibility-row".into() }).unwrap();
    let original = list(&doc);
    let token = snapshot_fingerprint(&original).unwrap();
    let mut hidden = original.clone();
    hidden.measurements[0].visible = !original.measurements[0].visible;
    assert_eq!(csv_checked(&original).unwrap(), csv_checked(&hidden).unwrap());
    assert!(snapshot_needs_refresh(&hidden, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn snapshot_refresh_distinguishes_csv_escaped_text_collisions() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "text-row".into() }).unwrap();
    let mut original = list(&doc);
    original.measurements[0].label = "=SUM(A1)".into();
    let mut changed = original.clone();
    changed.measurements[0].label = "'=SUM(A1)".into();
    assert_eq!(csv_checked(&original).unwrap(), csv_checked(&changed).unwrap());
    let token = snapshot_fingerprint(&original).unwrap();
    assert!(snapshot_needs_refresh(&changed, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn snapshot_refresh_distinguishes_equal_quantity_geometry() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "geometry-row".into() }).unwrap();
    let original = list(&doc);
    let mut changed = original.clone();
    changed.measurements[0].points = vec![[10.0, 10.0], [13.0, 14.0]];
    assert_eq!(csv_checked(&original).unwrap(), csv_checked(&changed).unwrap());
    let token = snapshot_fingerprint(&original).unwrap();
    assert!(snapshot_needs_refresh(&changed, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn snapshot_refresh_detects_calibration_metadata_changes() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 0.0]]), &Meta { date: None, id: "scale-row".into() }).unwrap();
    let original = list(&doc);
    let token = snapshot_fingerprint(&original).unwrap();
    let mut changed = original.clone();
    changed.measurements[0].scale.y *= 2.0;
    assert_eq!(csv_checked(&original).unwrap(), csv_checked(&changed).unwrap());
    assert_eq!(original.measurements[0].id, changed.measurements[0].id);
    assert!(snapshot_needs_refresh(&changed, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn shared_export_validation_rejects_invalid_listings_without_serialization() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "valid-row".into() }).unwrap();
    let original = list(&doc);
    assert!(validate_export_listing(&original).is_ok());
    let mut invalid = original.clone();
    invalid.truncated = true;
    assert!(validate_export_listing(&invalid).is_err());
    invalid = original.clone();
    invalid.measurements.push(original.measurements[0].clone());
    assert!(validate_export_listing(&invalid).is_err());
    invalid = original.clone();
    invalid.measurements[0].id.clear();
    assert!(validate_export_listing(&invalid).is_err());
    for value in [f64::NAN, f64::INFINITY, -1.0] {
        invalid = original.clone();
        invalid.measurements[0].reading.value = value;
        assert!(validate_export_listing(&invalid).is_err());
        assert!(csv_checked(&invalid).is_err());
    }
    assert!(validate_export_listing(&original).is_ok());
}

#[test]
fn repaired_row_ids_and_publication_survive_repeated_full_saves() {
    let mut doc = fixture("", "", &[]);
    for id in ["", "stable-row", "bad\nkey"] {
        add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: id.into() }).unwrap();
    }
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 2);
    let csv = csv_checked(&listing).unwrap();
    let token = snapshot_fingerprint(&listing).unwrap();
    let ids: Vec<_> = listing.measurements.iter().map(|row| row.id.clone()).collect();
    assert_eq!(ids[1], "stable-row");
    for _ in 0..3 {
        doc = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
        assert_eq!(pending_id_repairs(&doc).unwrap(), 0);
        let (reopened, changes) = prepare_export_with_changes(&mut doc).unwrap();
        assert_eq!(changes, 0);
        assert_eq!(reopened.measurements.iter().map(|row| row.id.clone()).collect::<Vec<_>>(), ids);
        assert_eq!(csv_checked(&reopened).unwrap(), csv);
        assert!(!snapshot_needs_refresh(&reopened, Some(&token)).unwrap());
    }
}

#[test]
fn xlsx_exports_reject_invalid_identity_and_accept_repaired_rows_after_reopen() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "bad\nkey".into() }).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("takeoff.xlsx");
    let invalid = list(&doc);
    assert!(crate::xlsx::write_new(&path, &invalid.measurements).is_err());
    assert!(crate::xlsx::write_new_checked(&path, &invalid).is_err());
    assert!(!path.exists());
    let (listing, changed) = prepare_export_with_changes(&mut doc).unwrap();
    assert_eq!(changed, 1);
    let reopened = Document::open(Arc::new(write_full(&doc, &SaveOptions::default()).unwrap())).unwrap();
    let persisted = list(&reopened);
    assert_eq!(persisted.measurements[0].id, listing.measurements[0].id);
    crate::xlsx::write_new_checked(&path, &persisted).unwrap();
    let legacy = dir.path().join("legacy.xlsx");
    crate::xlsx::write_new(&legacy, &persisted.measurements).unwrap();

    // Resolve the actual shared-string index referenced by the row ID cell.
    for workbook in [&path, &legacy] {
        use std::io::Read;
        let mut archive = zip::ZipArchive::new(std::fs::File::open(workbook).unwrap()).unwrap();
        let mut strings = String::new();
        archive.by_name("xl/sharedStrings.xml").unwrap().read_to_string(&mut strings).unwrap();
        let mut sheet = String::new();
        archive.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut sheet).unwrap();
        let id = &persisted.measurements[0].id;
        let entry = format!("<si><t>{id}</t></si>");
        let index = strings.split("<si>").skip(1).position(|part| format!("<si>{part}").starts_with(&entry)).unwrap();
        assert!(sheet.contains(&format!("<c r=\"I2\" t=\"s\"><v>{index}</v></c>")));
        assert!(sheet.contains(&format!("<c r=\"N2\"><v>{TAKEOFF_SCHEMA_VERSION}</v></c>")));
    }
}

#[test]
fn borrowed_export_validation_matches_complete_listing_validation() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "valid-row".into() }).unwrap();
    let original = list(&doc);
    assert!(validate_export_measurements(&original.measurements).is_ok());
    let mut invalid = original.clone();
    invalid.measurements.push(original.measurements[0].clone());
    assert!(validate_export_measurements(&invalid.measurements).is_err());
    invalid = original.clone();
    invalid.measurements[0].reading.value = f64::NAN;
    assert!(validate_export_measurements(&invalid.measurements).is_err());
    invalid = original.clone();
    invalid.measurements[0].id.clear();
    assert!(validate_export_measurements(&invalid.measurements).is_err());
    assert!(validate_export_listing(&original).is_ok());
}

#[test]
fn snapshot_refresh_rejects_csv_escaped_row_ids() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    let token = snapshot_fingerprint(&original).unwrap();
    for id in ["=row", "'=row", "+row", "-row", "@row"] {
        let mut changed = original.clone();
        changed.measurements[0].id = id.into();
        assert!(csv_checked(&changed).is_err());
        assert!(snapshot_fingerprint(&changed).is_err());
        assert!(snapshot_needs_refresh(&changed, Some(&token)).is_err());
    }
    let mut changed = original.clone();
    changed.measurements[0].id = "another-row".into();
    assert!(snapshot_needs_refresh(&changed, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn snapshot_refresh_tracks_derived_quantities() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    let token = snapshot_fingerprint(&original).unwrap();
    let mut changed = original.clone();
    changed.measurements[0].reading.area += 1.0;
    assert_eq!(csv_checked(&original).unwrap(), csv_checked(&changed).unwrap());
    assert!(snapshot_needs_refresh(&changed, Some(&token)).unwrap());
    assert!(!snapshot_needs_refresh(&original, Some(&token)).unwrap());
}

#[test]
fn checked_exports_reject_invalid_derived_quantities() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    for (field, value) in [(0, f64::NAN), (1, -1.0), (2, f64::INFINITY), (3, f64::NEG_INFINITY), (4, f64::NAN)] {
        let mut invalid = original.clone();
        let reading = &mut invalid.measurements[0].reading;
        match field {
            0 => reading.length = value,
            1 => reading.area = value,
            2 => reading.delta_x = value,
            3 => reading.delta_y = value,
            _ => reading.angle = value,
        }
        assert!(validate_export_listing(&invalid).is_err());
        assert!(csv_checked(&invalid).is_err());
        assert!(snapshot_fingerprint(&invalid).is_err());
    }
    let mut signed = original.clone();
    signed.measurements[0].reading.delta_x = -3.0;
    signed.measurements[0].reading.angle = -45.0;
    assert!(validate_export_listing(&signed).is_ok());
}

#[test]
fn checked_exports_reject_invalid_calibration_and_geometry() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    assert!(validate_export_listing(&original).is_ok());
    for field in 0..3 {
        let mut invalid = original.clone();
        let row = &mut invalid.measurements[0];
        match field {
            0 => row.scale.x = f64::NAN,
            1 => row.scale.y = 0.0,
            _ => row.points[0][0] = f64::INFINITY,
        }
        assert!(validate_export_listing(&invalid).is_err());
        assert!(csv_checked(&invalid).is_err());
        assert!(snapshot_fingerprint(&invalid).is_err());
    }
}

#[test]
fn checked_exports_reject_invalid_vertex_topology() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    assert!(csv_checked(&original).is_ok());
    for points in [vec![[0.0, 0.0]], vec![[0.0, 0.0], [0.0, 0.0]], vec![[0.0, 0.0], [3.0, 4.0], [5.0, 6.0]]] {
        let mut invalid = original.clone();
        invalid.measurements[0].points = points;
        assert!(validate_export_listing(&invalid).is_err());
        assert!(csv_checked(&invalid).is_err());
        assert!(snapshot_fingerprint(&invalid).is_err());
    }
}

#[test]
fn checked_exports_reject_overflowing_row_locations() {
    let mut doc = fixture("", "", &[]);
    add(&mut doc, &new(Kind::Distance, vec![[0.0, 0.0], [3.0, 4.0]]), &Meta { date: None, id: "stable-row".into() }).unwrap();
    let original = list(&doc);
    assert!(csv_checked(&original).is_ok());
    for page in [true, false] {
        let mut invalid = original.clone();
        if page {
            invalid.measurements[0].page = usize::MAX;
        } else {
            invalid.measurements[0].index = usize::MAX;
        }
        assert!(validate_export_listing(&invalid).is_err());
        assert!(csv_checked(&invalid).is_err());
        assert!(snapshot_fingerprint(&invalid).is_err());
    }
}
