// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Pure-geometry helpers used by the [`Zone`](super::Zone) API.
//!
//! `convex_hull`, `grid_outline`, and `expand_polygon` are re-exported from
//! the crate root because they are also useful standalone (e.g. by FFI
//! callers implementing their own zone logic).

use std::collections::{HashMap, HashSet};

use glam::Vec2;

/// Compute the 2D convex hull of a set of points (Andrew's monotone chain).
///
/// Returns vertices in counter-clockwise order. Collinear points on the hull
/// boundary are excluded. Returns an empty vec for fewer than 1 point, the
/// single point for 1, two points for 2.
pub fn convex_hull(points: &[Vec2]) -> Vec<Vec2> {
    let n = points.len();
    if n <= 2 {
        return points.to_vec();
    }

    let mut pts: Vec<Vec2> = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));

    // Build lower hull.
    let mut lower = Vec::with_capacity(n);
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0
        {
            lower.pop();
        }
        lower.push(p);
    }

    // Build upper hull.
    let mut upper = Vec::with_capacity(n);
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0
        {
            upper.pop();
        }
        upper.push(p);
    }

    // Remove the last point of each half (it's the first point of the other).
    lower.pop();
    upper.pop();
    lower.append(&mut upper);
    lower
}

/// 2D cross product of vectors OA and OB (positive = CCW turn).
pub(crate) fn cross(o: Vec2, a: Vec2, b: Vec2) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

/// Compute a concave outline by treating each trap as a grid cell.
///
/// Returns `Some(polygon)` in CCW order if the positions form a regular grid
/// (all pairwise distances are integer multiples of a detected spacing).
/// Returns `None` if grid detection fails or the region is disconnected.
pub fn grid_outline(positions: &[Vec2]) -> Option<Vec<Vec2>> {
    if positions.len() < 3 {
        return None;
    }

    // Detect grid spacing: minimum nonzero pairwise distance.
    let mut min_dist = f32::INFINITY;
    for i in 0..positions.len() {
        for j in (i + 1)..positions.len() {
            let d = positions[i].distance(positions[j]);
            if d > 1e-6 && d < min_dist {
                min_dist = d;
            }
        }
    }
    if min_dist == f32::INFINITY || min_dist < 1e-6 {
        return None;
    }
    let spacing = min_dist;
    let tol = spacing * 0.15;

    // Validate: all positions must snap to integer grid within tolerance.
    let origin = positions[0];
    let mut cells = HashSet::new();
    for &p in positions {
        let fx = (p.x - origin.x) / spacing;
        let fy = (p.y - origin.y) / spacing;
        let cx = fx.round() as i32;
        let cy = fy.round() as i32;
        let snap_x = origin.x + cx as f32 * spacing;
        let snap_y = origin.y + cy as f32 * spacing;
        if (p.x - snap_x).abs() > tol || (p.y - snap_y).abs() > tol {
            return None;
        }
        cells.insert((cx, cy));
    }

    // Validate connectivity (BFS from first cell).
    {
        // cells non-empty: `positions.len() >= 3` entries inserted above.
        let start = *cells.iter().next().expect("cells populated from positions");
        let mut visited = HashSet::new();
        let mut queue = vec![start];
        visited.insert(start);
        while let Some(c) = queue.pop() {
            for &(dx, dy) in &[(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let nb = (c.0 + dx, c.1 + dy);
                if cells.contains(&nb) && visited.insert(nb) {
                    queue.push(nb);
                }
            }
        }
        if visited.len() != cells.len() {
            return None; // Disconnected
        }
    }

    let half = spacing * 0.5;

    // Extract directed boundary edges. For a CCW polygon,
    // edges are directed so the interior is on the left.
    // Each edge is ((x0,y0), (x1,y1)).
    let mut edges: Vec<((i64, i64), (i64, i64))> = Vec::new();

    // Use integer coordinates (× 1000) to avoid float matching issues.
    let to_key = |x: f32, y: f32| -> (i64, i64) {
        ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64)
    };

    for &(cx, cy) in &cells {
        let x0 = origin.x + cx as f32 * spacing - half;
        let y0 = origin.y + cy as f32 * spacing - half;
        let x1 = x0 + spacing;
        let y1 = y0 + spacing;

        // Right neighbor missing → right edge going up
        if !cells.contains(&(cx + 1, cy)) {
            edges.push((to_key(x1, y0), to_key(x1, y1)));
        }
        // Top neighbor missing → top edge going left
        if !cells.contains(&(cx, cy + 1)) {
            edges.push((to_key(x1, y1), to_key(x0, y1)));
        }
        // Left neighbor missing → left edge going down
        if !cells.contains(&(cx - 1, cy)) {
            edges.push((to_key(x0, y1), to_key(x0, y0)));
        }
        // Bottom neighbor missing → bottom edge going right
        if !cells.contains(&(cx, cy - 1)) {
            edges.push((to_key(x0, y0), to_key(x1, y0)));
        }
    }

    if edges.is_empty() {
        return None;
    }

    // Chain edges into a polygon by matching endpoints.
    let mut edge_map: HashMap<(i64, i64), (i64, i64)> = HashMap::new();
    for &(from, to) in &edges {
        edge_map.insert(from, to);
    }

    let start = edges[0].0;
    let mut polygon_keys = vec![start];
    let mut current = edge_map.get(&start).copied()?;

    while current != start {
        polygon_keys.push(current);
        current = edge_map.get(&current).copied()?;
        if polygon_keys.len() > edges.len() + 1 {
            return None; // Safety: avoid infinite loop
        }
    }

    // Convert integer keys back to float and simplify collinear points.
    let raw: Vec<Vec2> = polygon_keys
        .iter()
        .map(|&(kx, ky)| Vec2::new(kx as f32 / 1000.0, ky as f32 / 1000.0))
        .collect();

    let mut simplified = Vec::with_capacity(raw.len());
    let m = raw.len();
    for i in 0..m {
        let prev = raw[(i + m - 1) % m];
        let curr = raw[i];
        let next = raw[(i + 1) % m];
        let d1 = curr - prev;
        let d2 = next - curr;
        // Keep vertex only if direction changes (cross product nonzero).
        if (d1.x * d2.y - d1.y * d2.x).abs() > 1e-6 {
            simplified.push(curr);
        }
    }

    if simplified.len() < 3 {
        return None;
    }

    Some(simplified)
}

/// Expand a polygon outward by `padding`.
///
/// Handles both convex and concave (reflex) vertices:
/// - **Convex**: pushed outward along the bisector of adjacent edge normals.
/// - **Reflex**: two points inserted (one per adjacent edge normal) to form
///   a correct rectangular notch at concave corners.
pub fn expand_polygon(polygon: &[Vec2], padding: f32) -> Vec<Vec2> {
    let n = polygon.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        let p = polygon[0];
        return vec![
            p + Vec2::new(-padding, -padding),
            p + Vec2::new(padding, -padding),
            p + Vec2::new(padding, padding),
            p + Vec2::new(-padding, padding),
        ];
    }
    if n == 2 {
        let d = (polygon[1] - polygon[0]).normalize_or_zero();
        let n_perp = Vec2::new(-d.y, d.x);
        return vec![
            polygon[0] - d * padding + n_perp * padding,
            polygon[1] + d * padding + n_perp * padding,
            polygon[1] + d * padding - n_perp * padding,
            polygon[0] - d * padding - n_perp * padding,
        ];
    }

    let max_offset = padding * 3.0;
    let mut result = Vec::with_capacity(n + 4);

    for i in 0..n {
        let prev = polygon[(i + n - 1) % n];
        let v = polygon[i];
        let next = polygon[(i + 1) % n];

        let e1 = (v - prev).normalize_or_zero();
        let e2 = (next - v).normalize_or_zero();

        // Outward normals (CCW polygon → right = outward).
        let n1 = Vec2::new(e1.y, -e1.x);
        let n2 = Vec2::new(e2.y, -e2.x);

        let cross_val = cross(prev, v, next);

        if cross_val > 0.0 {
            // Convex vertex: single point along bisector.
            let bisector = (n1 + n2).normalize_or_zero();
            let cos_half = bisector.dot(n1).max(0.01);
            let offset = (padding / cos_half).min(max_offset);
            result.push(v + bisector * offset);
        } else {
            // Reflex vertex: single corner point that preserves the
            // concave angle. Placed at the intersection of the two
            // adjacent offset edge lines.
            result.push(v + n1 * padding + n2 * padding);
        }
    }

    result
}

/// Axis-aligned bounding box of a point set.
pub(crate) fn aabb(points: &[Vec2]) -> (Vec2, Vec2) {
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for &p in points {
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}
