use tauri::image::Image;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayBadge {
    None,
    Ok,
    Syncing,
    Warn,
    Error,
    Paused,
}

fn blend_pixel(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, rgba: [u8; 4], alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || alpha <= 0.0 {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0)) * (rgba[3] as f32 / 255.0);
    if a <= 0.0 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    let dst_r = buf[idx] as f32 / 255.0;
    let dst_g = buf[idx + 1] as f32 / 255.0;
    let dst_b = buf[idx + 2] as f32 / 255.0;
    let dst_a = buf[idx + 3] as f32 / 255.0;

    let src_r = rgba[0] as f32 / 255.0;
    let src_g = rgba[1] as f32 / 255.0;
    let src_b = rgba[2] as f32 / 255.0;

    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    let out_r = (src_r * a + dst_r * dst_a * (1.0 - a)) / out_a;
    let out_g = (src_g * a + dst_g * dst_a * (1.0 - a)) / out_a;
    let out_b = (src_b * a + dst_b * dst_a * (1.0 - a)) / out_a;

    buf[idx] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 1e-6 {
        ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + t * vx);
    let dy = py - (ay + t * vy);
    (dx * dx + dy * dy).sqrt()
}

fn draw_circle(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32, rgba: [u8; 4]) {
    let min_x = (cx - radius - 1.5).floor() as i32;
    let max_x = (cx + radius + 1.5).ceil() as i32;
    let min_y = (cy - radius - 1.5).floor() as i32;
    let max_y = (cy + radius + 1.5).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let coverage = (radius + 0.5 - d).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_pixel(buf, w, h, x, y, rgba, coverage);
            }
        }
    }
}

fn draw_segment(
    buf: &mut [u8],
    w: u32,
    h: u32,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    half_width: f32,
    rgba: [u8; 4],
) {
    let min_x = (ax.min(bx) - half_width - 1.5).floor() as i32;
    let max_x = (ax.max(bx) + half_width + 1.5).ceil() as i32;
    let min_y = (ay.min(by) - half_width - 1.5).floor() as i32;
    let max_y = (ay.max(by) + half_width + 1.5).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let d = dist_to_segment(x as f32 + 0.5, y as f32 + 0.5, ax, ay, bx, by);
            let coverage = (half_width + 0.5 - d).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_pixel(buf, w, h, x, y, rgba, coverage);
            }
        }
    }
}

fn draw_sync_ring(buf: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, r: f32, half_width: f32) {
    let white = [255, 255, 255, 255];
    let min_x = (cx - r - half_width - 1.5).floor() as i32;
    let max_x = (cx + r + half_width + 1.5).ceil() as i32;
    let min_y = (cy - r - half_width - 1.5).floor() as i32;
    let max_y = (cy + r + half_width + 1.5).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = (x as f32 + 0.5) - cx;
            let dy = (y as f32 + 0.5) - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            // Leave two small opposite gaps to suggest circular motion/sync arrows.
            let angle = dy.atan2(dx).to_degrees();
            let in_gap = (angle > -22.0 && angle < 22.0) || (angle > 158.0 || angle < -158.0);
            if in_gap {
                continue;
            }
            let ring_d = (dist - r).abs();
            let coverage = (half_width + 0.5 - ring_d).clamp(0.0, 1.0);
            if coverage > 0.0 {
                blend_pixel(buf, w, h, x, y, white, coverage);
            }
        }
    }
    // Two small arrowheads on the top-right and bottom-left ends of the arcs.
    let ah = r * 0.42;
    draw_segment(buf, w, h, cx + r * 0.92, cy - r * 0.35, cx + r * 0.92 - ah, cy - r * 0.35 - ah * 0.35, half_width * 0.85, white);
    draw_segment(buf, w, h, cx - r * 0.92, cy + r * 0.35, cx - r * 0.92 + ah, cy + r * 0.35 + ah * 0.35, half_width * 0.85, white);
}

/// Renders a copy of the base tray icon with a crisp status badge in the bottom-right corner.
pub fn render_badged_icon(base: &Image<'_>, badge: TrayBadge) -> Image<'static> {
    let w = base.width();
    let h = base.height();
    let mut buf = base.rgba().to_vec();

    if badge == TrayBadge::None || w == 0 || h == 0 {
        return Image::new_owned(buf, w, h);
    }

    let size = w.min(h) as f32;
    let radius = (size * 0.25).max(4.5);
    let border = (size * 0.045).max(1.2);
    let margin = (size * 0.03).max(1.0);
    let cx = w as f32 - radius - border - margin;
    let cy = h as f32 - radius - border - margin;

    // Dark halo ring separates the badge cleanly from both the red app icon and any taskbar color.
    draw_circle(&mut buf, w, h, cx, cy, radius + border, [18, 18, 18, 240]);

    let fill = match badge {
        TrayBadge::Ok => [46, 160, 67, 255],      // Green
        TrayBadge::Syncing => [56, 139, 253, 255], // Blue
        TrayBadge::Warn => [210, 153, 34, 255],    // Amber
        TrayBadge::Error => [229, 57, 53, 255],    // Red
        TrayBadge::Paused => [125, 133, 144, 255], // Gray
        TrayBadge::None => [0, 0, 0, 0],
    };
    draw_circle(&mut buf, w, h, cx, cy, radius, fill);

    let white = [255, 255, 255, 255];
    let stroke = (radius * 0.22).max(1.1);

    match badge {
        TrayBadge::Ok => {
            // Checkmark ✓
            let x1 = cx - radius * 0.44;
            let y1 = cy + radius * 0.02;
            let x2 = cx - radius * 0.10;
            let y2 = cy + radius * 0.38;
            let x3 = cx + radius * 0.48;
            let y3 = cy - radius * 0.34;
            draw_segment(&mut buf, w, h, x1, y1, x2, y2, stroke, white);
            draw_segment(&mut buf, w, h, x2, y2, x3, y3, stroke, white);
        }
        TrayBadge::Syncing => {
            draw_sync_ring(&mut buf, w, h, cx, cy, radius * 0.48, stroke * 0.85);
        }
        TrayBadge::Error => {
            // Cross ×
            let d = radius * 0.36;
            draw_segment(&mut buf, w, h, cx - d, cy - d, cx + d, cy + d, stroke, white);
            draw_segment(&mut buf, w, h, cx + d, cy - d, cx - d, cy + d, stroke, white);
        }
        TrayBadge::Warn => {
            // Exclamation !
            draw_segment(
                &mut buf,
                w,
                h,
                cx,
                cy - radius * 0.44,
                cx,
                cy + radius * 0.08,
                stroke * 0.95,
                white,
            );
            draw_circle(&mut buf, w, h, cx, cy + radius * 0.40, stroke * 1.05, white);
        }
        TrayBadge::Paused => {
            // Pause bars ⏸
            let dx = radius * 0.24;
            let dy = radius * 0.36;
            draw_segment(&mut buf, w, h, cx - dx, cy - dy, cx - dx, cy + dy, stroke * 0.9, white);
            draw_segment(&mut buf, w, h, cx + dx, cy - dy, cx + dx, cy + dy, stroke * 0.9, white);
        }
        TrayBadge::None => {}
    }

    Image::new_owned(buf, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_badges_without_panic() {
        let base_rgba = vec![200u8; 32 * 32 * 4];
        let base = Image::new_owned(base_rgba, 32, 32);
        for badge in [
            TrayBadge::None,
            TrayBadge::Ok,
            TrayBadge::Syncing,
            TrayBadge::Warn,
            TrayBadge::Error,
            TrayBadge::Paused,
        ] {
            let out = render_badged_icon(&base, badge);
            assert_eq!(out.width(), 32);
            assert_eq!(out.height(), 32);
            assert_eq!(out.rgba().len(), 32 * 32 * 4);
        }
    }
}
