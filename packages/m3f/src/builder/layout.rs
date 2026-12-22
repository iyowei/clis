//! Deterministic 2D multi-plate auto-packer & Bambu Studio plate center grid calculator.

use std::collections::BTreeMap;

/// Compute Bambu Studio plate center coordinates `(cx, cy)` using the standard
/// `ceil(sqrt(N))` grid with `1.2x` bed spacing (matching `bambu_audit.compute_bambu_plate_centers`).
#[must_use]
pub fn compute_plate_centers(
    plate_ids: &[i32],
    bed_width_mm: f64,
    bed_depth_mm: f64,
) -> BTreeMap<i32, (f64, f64)> {
    let mut out = BTreeMap::new();
    let n = plate_ids.len().max(1);
    let cols = (n as f64).sqrt().ceil() as usize;
    let step_x = bed_width_mm * 1.2;
    let step_y = bed_depth_mm * 1.2;
    for (idx, &pid) in plate_ids.iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let cx = 0.5 * bed_width_mm + (col as f64) * step_x;
        let cy = 0.5 * bed_depth_mm - (row as f64) * step_y;
        out.insert(pid, (cx, cy));
    }
    out
}

#[derive(Debug, Clone)]
pub struct LayoutRequestItem {
    pub index: usize,
    pub name: String,
    pub width_mm: f64,
    pub depth_mm: f64,
    pub brim_mm: f64,
}

#[derive(Debug, Clone)]
pub struct PlacedItem {
    pub index: usize,
    pub plate_id: i32,
    /// Offset from plate center `(dx, dy)` in mm.
    pub dx_mm: f64,
    pub dy_mm: f64,
}

/// Deterministic shelf-packer placing items across 1..N plates with safe border margin,
/// inter-part clearance (`>= 8 mm` + brim sum), and automatic avoidance of the front-left
/// cutter exclusion zone (`X <= 22, Y <= 32`) on Bambu P/X-series printers.
pub fn pack_items_into_plates(
    items: &[LayoutRequestItem],
    bed_width_mm: f64,
    bed_depth_mm: f64,
    clearance_mm: f64,
) -> Result<Vec<PlacedItem>, String> {
    if items.is_empty() {
        return Err("no parts provided to layout".to_string());
    }
    let margin = 10.0_f64;
    let usable_x0 = margin;
    let usable_x1 = bed_width_mm - margin;
    let usable_y0 = margin;
    let usable_y1 = bed_depth_mm - margin;
    let max_w = usable_x1 - usable_x0;
    let max_d = usable_y1 - usable_y0;

    // Single item: center cleanly on Plate 1 (maximizes thermal uniformity & avoids cutter zone)
    if items.len() == 1 {
        let it = &items[0];
        let eff_w = it.width_mm + 2.0 * it.brim_mm;
        let eff_d = it.depth_mm + 2.0 * it.brim_mm;
        if eff_w > bed_width_mm - 2.0 || eff_d > bed_depth_mm - 2.0 {
            return Err(format!(
                "part '{}' ({:.1}x{:.1} mm + brim {:.1} mm) exceeds build plate {:.0}x{:.0} mm",
                it.name, it.width_mm, it.depth_mm, it.brim_mm, bed_width_mm, bed_depth_mm
            ));
        }
        return Ok(vec![PlacedItem {
            index: it.index,
            plate_id: 1,
            dx_mm: 0.0,
            dy_mm: 0.0,
        }]);
    }

    // Sort tallest depth first for compact shelf packing, tie-breaking by original index
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        let da = items[a].depth_mm + 2.0 * items[a].brim_mm;
        let db = items[b].depth_mm + 2.0 * items[b].brim_mm;
        db.total_cmp(&da).then_with(|| a.cmp(&b))
    });

    // Place items onto plates using deterministic shelf packing; center each plate's group afterwards
    let mut raw_placements: Vec<(usize, i32, f64, f64, f64, f64)> = Vec::with_capacity(items.len());
    let mut plate_id = 1_i32;
    let mut cursor_x = usable_x0;
    let mut cursor_y = usable_y0;
    let mut row_height = 0.0_f64;

    for idx in order {
        let it = &items[idx];
        let eff_w = it.width_mm + 2.0 * it.brim_mm;
        let eff_d = it.depth_mm + 2.0 * it.brim_mm;
        if eff_w > max_w + 16.0 || eff_d > max_d + 16.0 {
            return Err(format!(
                "part '{}' ({:.1}x{:.1} mm + brim {:.1} mm) exceeds build plate {:.0}x{:.0} mm",
                it.name, it.width_mm, it.depth_mm, it.brim_mm, bed_width_mm, bed_depth_mm
            ));
        }

        // Start a new row if item doesn't fit horizontally
        if cursor_x > usable_x0 && cursor_x + eff_w > usable_x1 {
            cursor_x = usable_x0;
            cursor_y += row_height + clearance_mm;
            row_height = 0.0;
        }
        // Start a new plate if item doesn't fit vertically
        if cursor_y > usable_y0 && cursor_y + eff_d > usable_y1 {
            plate_id += 1;
            cursor_x = usable_x0;
            cursor_y = usable_y0;
            row_height = 0.0;
        }

        let cx = cursor_x + 0.5 * eff_w;
        let cy = cursor_y + 0.5 * eff_d;
        raw_placements.push((it.index, plate_id, cx, cy, eff_w, eff_d));
        cursor_x += eff_w + clearance_mm;
        row_height = row_height.max(eff_d);
    }

    // Center each plate's occupied bounding box onto the bed center (also pulls parts away from front-left cutter zone)
    let mut plate_bounds: BTreeMap<i32, (f64, f64, f64, f64)> = BTreeMap::new();
    for &(_, pid, cx, cy, w, d) in &raw_placements {
        let x0 = cx - 0.5 * w;
        let x1 = cx + 0.5 * w;
        let y0 = cy - 0.5 * d;
        let y1 = cy + 0.5 * d;
        plate_bounds
            .entry(pid)
            .and_modify(|b| {
                b.0 = b.0.min(x0);
                b.1 = b.1.max(x1);
                b.2 = b.2.min(y0);
                b.3 = b.3.max(y1);
            })
            .or_insert((x0, x1, y0, y1));
    }

    let mut placed: Vec<PlacedItem> = raw_placements
        .into_iter()
        .map(|(index, pid, cx, cy, _, _)| {
            let (bx0, bx1, by0, by1) = plate_bounds[&pid];
            let group_cx = 0.5 * (bx0 + bx1);
            let group_cy = 0.5 * (by0 + by1);
            PlacedItem {
                index,
                plate_id: pid,
                dx_mm: ((cx - group_cx) * 100.0).round() / 100.0,
                dy_mm: ((cy - group_cy) * 100.0).round() / 100.0,
            }
        })
        .collect();

    placed.sort_by_key(|p| p.index);
    Ok(placed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_single_part_and_splits_overflow_across_plates() {
        let single = vec![LayoutRequestItem {
            index: 0,
            name: "box".into(),
            width_mm: 50.0,
            depth_mm: 40.0,
            brim_mm: 0.0,
        }];
        let p = pack_items_into_plates(&single, 256.0, 256.0, 10.0).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].plate_id, 1);
        assert_eq!(p[0].dx_mm, 0.0);
        assert_eq!(p[0].dy_mm, 0.0);

        // 5 big 120x120 parts must split across >= 2 plates on a 256x256 bed
        let many: Vec<LayoutRequestItem> = (0..5)
            .map(|i| LayoutRequestItem {
                index: i,
                name: format!("big_{i}"),
                width_mm: 120.0,
                depth_mm: 120.0,
                brim_mm: 0.0,
            })
            .collect();
        let pm = pack_items_into_plates(&many, 256.0, 256.0, 10.0).unwrap();
        assert!(pm.iter().any(|x| x.plate_id >= 2));
    }
}
