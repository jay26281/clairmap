//! 检测后处理的几何部分（ADR-0037 D76 第 2 点，按 PaddleOCR 的 `DBPostProcess` 做）：概率图二值化后的连通域、凸包、
//! 最小外接矩形（旋转卡壳）、按面积 / 周长外扩、四个角点的排序，以及行的阅读顺序。
//!
//! 全部是纯计算：输入是模型输出的概率图（不可信文件间接决定其内容），所以每一步都有上界——连通域数到
//! [`MAX_CANDIDATES`] 即停，栈与点集随像素数线性增长、不递归。

/// 二值化阈值（PaddleOCR `thresh`）。
pub(crate) const BIN_THRESHOLD: f32 = 0.3;
/// 框内平均概率低于此值的候选丢弃（PaddleOCR `box_thresh`）。
pub(crate) const BOX_THRESHOLD: f32 = 0.5;
/// 外扩比例（RapidOCR 的 `unclip_ratio`）。
pub(crate) const UNCLIP_RATIO: f32 = 1.6;
/// 候选连通域的上限（PaddleOCR `max_candidates`）。
pub(crate) const MAX_CANDIDATES: usize = 1000;
/// 短边小于这个值（概率图像素）的候选丢弃（PaddleOCR `min_size`）。
const MIN_SIDE: f32 = 3.0;

/// 一个点（概率图或原图坐标，单位是像素）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// 一个旋转矩形的四个角，按左上、右上、右下、左下排好（PaddleOCR `get_mini_boxes` 的顺序）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Quad(pub(crate) [Point; 4]);

impl Quad {
    /// 宽（上下两条边取长者）。
    pub(crate) fn width(&self) -> f32 {
        let [tl, tr, br, bl] = self.0;
        dist(tl, tr).max(dist(bl, br))
    }

    /// 高（左右两条边取长者）。
    pub(crate) fn height(&self) -> f32 {
        let [tl, tr, br, bl] = self.0;
        dist(tl, bl).max(dist(tr, br))
    }

    /// 每个点乘以 `sx`、`sy` 再加上 `(dx, dy)`。
    pub(crate) fn map(&self, sx: f32, sy: f32, dx: f32, dy: f32) -> Quad {
        Quad(self.0.map(|p| Point {
            x: p.x * sx + dx,
            y: p.y * sy + dy,
        }))
    }

    /// 坐标夹到 `[0, w] × [0, h]`。
    pub(crate) fn clamp(&self, w: f32, h: f32) -> Quad {
        Quad(self.0.map(|p| Point {
            x: p.x.clamp(0.0, w),
            y: p.y.clamp(0.0, h),
        }))
    }

    /// 轴对齐的外接框 `(x0, y0, x1, y1)`。
    pub(crate) fn bounds(&self) -> (f32, f32, f32, f32) {
        let xs = self.0.map(|p| p.x);
        let ys = self.0.map(|p| p.y);
        (
            xs.iter().copied().fold(f32::INFINITY, f32::min),
            ys.iter().copied().fold(f32::INFINITY, f32::min),
            xs.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            ys.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        )
    }

    /// 中心点。
    pub(crate) fn center(&self) -> Point {
        let sum = self
            .0
            .iter()
            .fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
        Point {
            x: sum.0 / 4.0,
            y: sum.1 / 4.0,
        }
    }
}

fn dist(a: Point, b: Point) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn cross(o: Point, a: Point, b: Point) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

/// 二值化后做 2×2 膨胀（见 [`text_boxes`]）。
fn dilate(prob: &[f32], w: usize, h: usize) -> Vec<bool> {
    let binary: Vec<bool> = prob[..w * h].iter().map(|&p| p > BIN_THRESHOLD).collect();
    let mut out = binary.clone();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if out[i] {
                continue;
            }
            out[i] = (x > 0 && binary[i - 1])
                || (y > 0 && binary[i - w])
                || (x > 0 && y > 0 && binary[i - w - 1]);
        }
    }
    out
}

/// 概率图（行优先，`w × h`）里的文字框：二值化、8 连通的连通域，每个连通域取最小外接矩形，算框内平均概率，
/// 外扩后再取一次最小外接矩形。返回概率图坐标下的四边形与得分。最多 [`MAX_CANDIDATES`] 个连通域。
pub(crate) fn text_boxes(prob: &[f32], w: usize, h: usize) -> Vec<(Quad, f32)> {
    let mut out = Vec::new();
    if w == 0 || h == 0 || prob.len() < w.saturating_mul(h) {
        return out;
    }
    // 二值图膨胀一次（RapidOCR `use_dilation`：2×2 核，锚点在右下，像素自己或左、上、左上任一为前景即为前景）。
    // 连通域在膨胀后的图上找，框的得分仍按原概率图算。
    let mask = dilate(prob, w, h);
    let mut seen = vec![false; w * h];
    let mut stack: Vec<usize> = Vec::new();
    let mut component: Vec<Point> = Vec::new();
    let mut candidates = 0usize;
    for start in 0..w * h {
        if seen[start] || !mask[start] {
            continue;
        }
        if candidates >= MAX_CANDIDATES {
            break;
        }
        candidates += 1;
        // 连通域：只收边界像素（四邻里有背景或在图边上的像素），凸包只取决于它们。
        component.clear();
        stack.clear();
        stack.push(start);
        seen[start] = true;
        while let Some(index) = stack.pop() {
            let (x, y) = (index % w, index / w);
            let mut boundary = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
            for (dx, dy) in NEIGHBOURS {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                    continue;
                }
                let next = ny as usize * w + nx as usize;
                if !mask[next] {
                    if dx == 0 || dy == 0 {
                        boundary = true;
                    }
                    continue;
                }
                if !seen[next] {
                    seen[next] = true;
                    stack.push(next);
                }
            }
            if boundary {
                component.push(Point {
                    x: x as f32,
                    y: y as f32,
                });
            }
        }
        let Some((quad, short)) = min_area_rect(&component) else {
            continue;
        };
        if short < MIN_SIDE {
            continue;
        }
        let score = box_score(prob, w, h, &quad);
        if score < BOX_THRESHOLD {
            continue;
        }
        let expanded = unclip(&quad, UNCLIP_RATIO);
        if expanded.width().min(expanded.height()) < MIN_SIDE + 2.0 {
            continue;
        }
        out.push((expanded, score));
    }
    out
}

const NEIGHBOURS: [(isize, isize); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// 点集的凸包（Andrew 单调链，逆时针，不含共线点）。
pub(crate) fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut pts: Vec<Point> = points.to_vec();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let mut hull: Vec<Point> = Vec::with_capacity(pts.len() * 2);
    for &p in &pts {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    let lower = hull.len() + 1;
    for &p in pts.iter().rev().skip(1) {
        while hull.len() >= lower && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

/// 最小外接矩形（像素中心连成的凸包上做旋转卡壳；与 OpenCV `minAreaRect` 一样以像素中心为点）。返回排好序的四个角与短边长。
/// 像素中心的包络比像素本身小半个像素，这里各边外推 0.5 补回（单像素宽的连通域不至于退化成线段）。
pub(crate) fn min_area_rect(points: &[Point]) -> Option<(Quad, f32)> {
    let hull = convex_hull(points);
    if hull.is_empty() {
        return None;
    }
    let mut best: Option<(f32, [Point; 4], f32)> = None;
    let edges: Vec<(Point, Point)> = if hull.len() == 1 {
        vec![(
            hull[0],
            Point {
                x: hull[0].x + 1.0,
                y: hull[0].y,
            },
        )]
    } else {
        (0..hull.len())
            .map(|i| (hull[i], hull[(i + 1) % hull.len()]))
            .collect()
    };
    for (a, b) in edges {
        let len = dist(a, b);
        if len <= f32::EPSILON {
            continue;
        }
        let (ux, uy) = ((b.x - a.x) / len, (b.y - a.y) / len);
        let (vx, vy) = (-uy, ux);
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &hull {
            let u = p.x * ux + p.y * uy;
            let v = p.x * vx + p.y * vy;
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
        u0 -= 0.5;
        v0 -= 0.5;
        u1 += 0.5;
        v1 += 0.5;
        let area = (u1 - u0) * (v1 - v0);
        if best
            .as_ref()
            .is_none_or(|(best_area, _, _)| area < *best_area)
        {
            let corner = |u: f32, v: f32| Point {
                x: u * ux + v * vx,
                y: u * uy + v * vy,
            };
            let corners = [
                corner(u0, v0),
                corner(u1, v0),
                corner(u1, v1),
                corner(u0, v1),
            ];
            best = Some((area, corners, (u1 - u0).min(v1 - v0)));
        }
    }
    best.map(|(_, corners, short)| (order_corners(corners), short))
}

/// 四个角排成左上、右上、右下、左下（PaddleOCR `get_mini_boxes`：按 x 排序，左边两点里 y 小的是左上，右边两点里 y 小的是右上）。
pub(crate) fn order_corners(mut corners: [Point; 4]) -> Quad {
    corners.sort_by(|a, b| a.x.total_cmp(&b.x));
    let (tl, bl) = if corners[1].y > corners[0].y {
        (corners[0], corners[1])
    } else {
        (corners[1], corners[0])
    };
    let (tr, br) = if corners[3].y > corners[2].y {
        (corners[2], corners[3])
    } else {
        (corners[3], corners[2])
    };
    Quad([tl, tr, br, bl])
}

/// 框内平均概率（PaddleOCR 的 `box_score_fast`：外接框里落在四边形内的像素取平均）。
pub(crate) fn box_score(prob: &[f32], w: usize, h: usize, quad: &Quad) -> f32 {
    let (x0, y0, x1, y1) = quad.bounds();
    let xs = (
        x0.floor().max(0.0) as usize,
        (x1.ceil().max(0.0) as usize).min(w - 1),
    );
    let ys = (
        y0.floor().max(0.0) as usize,
        (y1.ceil().max(0.0) as usize).min(h - 1),
    );
    let (mut sum, mut count) = (0.0f64, 0u64);
    for y in ys.0..=ys.1 {
        for x in xs.0..=xs.1 {
            if inside(
                quad,
                Point {
                    x: x as f32,
                    y: y as f32,
                },
            ) {
                sum += f64::from(prob[y * w + x]);
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64) as f32
    }
}

/// 点在凸四边形内（含边界）。
fn inside(quad: &Quad, p: Point) -> bool {
    let q = quad.0;
    let mut sign = 0.0f32;
    for i in 0..4 {
        let c = cross(q[i], q[(i + 1) % 4], p);
        if c.abs() <= 1e-3 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// 按面积 / 周长外扩（PaddleOCR 用 pyclipper 的圆角外扩再取最小外接矩形；矩形外扩 `d` 后的最小外接矩形就是
/// 四边各推出 `d` 的同心矩形，所以这里直接推）。
pub(crate) fn unclip(quad: &Quad, ratio: f32) -> Quad {
    let (w, h) = (quad.width(), quad.height());
    if w <= 0.0 || h <= 0.0 {
        return *quad;
    }
    let d = w * h * ratio / (2.0 * (w + h));
    let [tl, tr, _, bl] = quad.0;
    let len_u = dist(tl, tr).max(f32::EPSILON);
    let len_v = dist(tl, bl).max(f32::EPSILON);
    let (ux, uy) = ((tr.x - tl.x) / len_u, (tr.y - tl.y) / len_u);
    let (vx, vy) = ((bl.x - tl.x) / len_v, (bl.y - tl.y) / len_v);
    let c = quad.center();
    let (hw, hh) = (w / 2.0 + d, h / 2.0 + d);
    let corner = |su: f32, sv: f32| Point {
        x: c.x + su * hw * ux + sv * hh * vx,
        y: c.y + su * hw * uy + sv * hh * vy,
    };
    order_corners([
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(1.0, 1.0),
        corner(-1.0, 1.0),
    ])
}

/// 行的阅读顺序：先按左上角的 y、再按 x 排；相邻两行的 y 差不到两者较矮者的一半时视为同一行，按 x 排
/// （PaddleOCR `sorted_boxes` 的做法，阈值随行高而不是固定 10 像素）。
pub(crate) fn reading_order<T>(items: &mut [(Quad, T)]) {
    items.sort_by(|a, b| {
        let (pa, pb) = (a.0.0[0], b.0.0[0]);
        pa.y.total_cmp(&pb.y).then(pa.x.total_cmp(&pb.x))
    });
    // 冒泡式的相邻交换，次数有上界（n²），n 不超过 OCR 行数上限。
    let n = items.len();
    for i in 0..n.saturating_sub(1) {
        let mut j = i;
        loop {
            let (a, b) = (&items[j].0, &items[j + 1].0);
            let tolerance = a.height().min(b.height()) / 2.0;
            if (b.0[0].y - a.0[0].y).abs() < tolerance && b.0[0].x < a.0[0].x {
                items.swap(j, j + 1);
            } else {
                break;
            }
            if j == 0 {
                break;
            }
            j -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_min_area_rect_of_axis_aligned_block() {
        let mut points = Vec::new();
        for y in 10..20 {
            for x in 5..45 {
                points.push(pt(x as f32, y as f32));
            }
        }
        let (quad, short) = min_area_rect(&points).expect("矩形");
        assert!((short - 10.0).abs() < 1e-3, "{short}");
        let (x0, y0, x1, y1) = quad.bounds();
        assert!(
            (x0 - 4.5).abs() < 1e-3 && (y0 - 9.5).abs() < 1e-3,
            "{quad:?}"
        );
        assert!(
            (x1 - 44.5).abs() < 1e-3 && (y1 - 19.5).abs() < 1e-3,
            "{quad:?}"
        );
        // 左上、右上、右下、左下
        assert!(quad.0[0].x < quad.0[1].x && quad.0[0].y < quad.0[3].y);
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_min_area_rect_follows_rotation() {
        // 斜 45° 的一条线：最小外接矩形的短边接近 1 像素宽，长边接近对角线长。
        let points: Vec<Point> = (0..50).map(|i| pt(i as f32, i as f32)).collect();
        let (quad, short) = min_area_rect(&points).expect("矩形");
        assert!(short < 2.0, "{short}");
        assert!(quad.width().max(quad.height()) > 69.0, "{quad:?}");
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_unclip_expands_each_side_by_area_over_perimeter() {
        let quad = Quad([pt(0.0, 0.0), pt(100.0, 0.0), pt(100.0, 20.0), pt(0.0, 20.0)]);
        let expanded = unclip(&quad, 1.6);
        let d = 100.0 * 20.0 * 1.6 / (2.0 * 120.0);
        assert!((expanded.width() - (100.0 + 2.0 * d)).abs() < 1e-3);
        assert!((expanded.height() - (20.0 + 2.0 * d)).abs() < 1e-3);
        let (x0, y0, _, _) = expanded.bounds();
        assert!((x0 + d).abs() < 1e-3 && (y0 + d).abs() < 1e-3);
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_text_boxes_finds_separate_lines_and_drops_noise() {
        let (w, h) = (100usize, 60usize);
        let mut prob = vec![0.0f32; w * h];
        for y in 10..18 {
            for x in 10..90 {
                prob[y * w + x] = 0.9;
            }
        }
        for y in 30..38 {
            for x in 20..60 {
                prob[y * w + x] = 0.8;
            }
        }
        // 噪点：概率过阈值但框内平均低、面积小
        prob[50 * w + 50] = 0.35;
        let boxes = text_boxes(&prob, w, h);
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        assert!(boxes.iter().all(|(_, score)| *score >= BOX_THRESHOLD));
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_reading_order_is_top_to_bottom_then_left_to_right() {
        let line = |x: f32, y: f32| {
            Quad([
                pt(x, y),
                pt(x + 30.0, y),
                pt(x + 30.0, y + 10.0),
                pt(x, y + 10.0),
            ])
        };
        let mut items = vec![
            (line(100.0, 52.0), "d"),
            (line(0.0, 50.0), "c"),
            (line(60.0, 1.0), "b"),
            (line(0.0, 3.0), "a"),
        ];
        reading_order(&mut items);
        let order: Vec<&str> = items.iter().map(|(_, t)| *t).collect();
        assert_eq!(order, ["a", "b", "c", "d"]);
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_text_boxes_stops_at_candidate_limit() {
        // 棋盘格：每个孤立像素都是一个连通域（8 连通下对角相连，所以隔两格放一个）。
        let (w, h) = (300usize, 300usize);
        let mut prob = vec![0.0f32; w * h];
        for y in (0..h).step_by(3) {
            for x in (0..w).step_by(3) {
                prob[y * w + x] = 0.9;
            }
        }
        // 单像素连通域短边 1 < 3，全部丢弃；关键是不超过上限地结束
        assert!(text_boxes(&prob, w, h).is_empty());
    }
}
