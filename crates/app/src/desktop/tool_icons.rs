use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};
use std::f32::consts::{PI, TAU};

const DESIGN_SIZE: f32 = 24.0;
const DEFAULT_STROKE: f32 = 1.7;
const MIN_STROKE: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ToolIcon {
    Select,
    Subselect,
    FreeTransform,
    Lasso,
    Rotate,
    Scale,
    Pivot,
    Pen,
    Pencil,
    Brush,
    Line,
    Rectangle,
    Ellipse,
    Polygon,
    Text,
    Eraser,
    Bezier,
    FillBucket,
    InkBottle,
    Eyedropper,
    Gradient,
    SwapColors,
    NoColor,
    Hand,
    ZoomIn,
    ZoomOut,
    FitStage,
    ActualSize,
    Grid,
    Ruler,
    Snap,
    Symbol,
    MovieClip,
    Graphic,
    Group,
    Ungroup,
    Keyframe,
    BlankKeyframe,
    OnionSkin,
    Bone,
    Camera,
    Mask,
}

impl ToolIcon {
    pub(crate) const ALL: [Self; 42] = [
        Self::Select,
        Self::Subselect,
        Self::FreeTransform,
        Self::Lasso,
        Self::Rotate,
        Self::Scale,
        Self::Pivot,
        Self::Pen,
        Self::Pencil,
        Self::Brush,
        Self::Line,
        Self::Rectangle,
        Self::Ellipse,
        Self::Polygon,
        Self::Text,
        Self::Eraser,
        Self::Bezier,
        Self::FillBucket,
        Self::InkBottle,
        Self::Eyedropper,
        Self::Gradient,
        Self::SwapColors,
        Self::NoColor,
        Self::Hand,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::FitStage,
        Self::ActualSize,
        Self::Grid,
        Self::Ruler,
        Self::Snap,
        Self::Symbol,
        Self::MovieClip,
        Self::Graphic,
        Self::Group,
        Self::Ungroup,
        Self::Keyframe,
        Self::BlankKeyframe,
        Self::OnionSkin,
        Self::Bone,
        Self::Camera,
        Self::Mask,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Subselect => "subselect",
            Self::FreeTransform => "free_transform",
            Self::Lasso => "lasso",
            Self::Rotate => "rotate",
            Self::Scale => "scale",
            Self::Pivot => "pivot",
            Self::Pen => "pen",
            Self::Pencil => "pencil",
            Self::Brush => "brush",
            Self::Line => "line",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "ellipse",
            Self::Polygon => "polygon",
            Self::Text => "text",
            Self::Eraser => "eraser",
            Self::Bezier => "bezier",
            Self::FillBucket => "fill_bucket",
            Self::InkBottle => "ink_bottle",
            Self::Eyedropper => "eyedropper",
            Self::Gradient => "gradient",
            Self::SwapColors => "swap_colors",
            Self::NoColor => "no_color",
            Self::Hand => "hand",
            Self::ZoomIn => "zoom_in",
            Self::ZoomOut => "zoom_out",
            Self::FitStage => "fit_stage",
            Self::ActualSize => "actual_size",
            Self::Grid => "grid",
            Self::Ruler => "ruler",
            Self::Snap => "snap",
            Self::Symbol => "symbol",
            Self::MovieClip => "movie_clip",
            Self::Graphic => "graphic",
            Self::Group => "group",
            Self::Ungroup => "ungroup",
            Self::Keyframe => "keyframe",
            Self::BlankKeyframe => "blank_keyframe",
            Self::OnionSkin => "onion_skin",
            Self::Bone => "bone",
            Self::Camera => "camera",
            Self::Mask => "mask",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Select => "选择",
            Self::Subselect => "子选择",
            Self::FreeTransform => "自由变换",
            Self::Lasso => "套索",
            Self::Rotate => "旋转",
            Self::Scale => "缩放",
            Self::Pivot => "变换中心",
            Self::Pen => "钢笔",
            Self::Pencil => "铅笔",
            Self::Brush => "画笔",
            Self::Line => "直线",
            Self::Rectangle => "矩形",
            Self::Ellipse => "椭圆",
            Self::Polygon => "多边形",
            Self::Text => "文本",
            Self::Eraser => "橡皮擦",
            Self::Bezier => "贝塞尔曲线",
            Self::FillBucket => "油漆桶",
            Self::InkBottle => "墨水瓶",
            Self::Eyedropper => "吸管",
            Self::Gradient => "渐变",
            Self::SwapColors => "交换颜色",
            Self::NoColor => "无颜色",
            Self::Hand => "手形平移",
            Self::ZoomIn => "放大",
            Self::ZoomOut => "缩小",
            Self::FitStage => "适合舞台",
            Self::ActualSize => "原始比例",
            Self::Grid => "网格",
            Self::Ruler => "标尺",
            Self::Snap => "吸附",
            Self::Symbol => "元件",
            Self::MovieClip => "影片剪辑",
            Self::Graphic => "图形元件",
            Self::Group => "编组",
            Self::Ungroup => "取消编组",
            Self::Keyframe => "关键帧",
            Self::BlankKeyframe => "空白关键帧",
            Self::OnionSkin => "洋葱皮",
            Self::Bone => "骨骼",
            Self::Camera => "摄像机",
            Self::Mask => "遮罩",
        }
    }

    pub(crate) fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let Some(geometry) = IconGeometry::new(rect) else {
            return;
        };
        self.paint_with_width(painter, rect, color, geometry.stroke_width());
    }

    pub(crate) fn paint_with_width(
        self,
        painter: &Painter,
        rect: Rect,
        color: Color32,
        stroke_width: f32,
    ) {
        if !stroke_width.is_finite() || stroke_width <= 0.0 {
            return;
        }
        let Some(geometry) = IconGeometry::new(rect) else {
            return;
        };
        let icon = IconPainter {
            painter,
            geometry,
            color,
            stroke: Stroke::new(stroke_width, color),
        };
        icon.paint(self);
    }
}

#[derive(Clone, Copy)]
struct IconGeometry {
    origin: Pos2,
    scale: f32,
}

impl IconGeometry {
    fn new(rect: Rect) -> Option<Self> {
        if !rect.is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return None;
        }
        let side = rect.width().min(rect.height());
        if !side.is_finite() || side <= 0.0 {
            return None;
        }
        let scale = side / DESIGN_SIZE;
        let origin = rect.center() - vec2(side * 0.5, side * 0.5);
        Some(Self { origin, scale })
    }

    fn point(self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn stroke_width(self) -> f32 {
        (DEFAULT_STROKE * self.scale).max(MIN_STROKE)
    }
}

struct IconPainter<'a> {
    painter: &'a Painter,
    geometry: IconGeometry,
    color: Color32,
    stroke: Stroke,
}

impl IconPainter<'_> {
    fn point(&self, x: f32, y: f32) -> Pos2 {
        self.geometry.point(x, y)
    }

    fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.line_with_color(x1, y1, x2, y2, self.color);
    }

    fn line_with_color(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: Color32) {
        self.painter.line_segment(
            [self.point(x1, y1), self.point(x2, y2)],
            Stroke::new(self.stroke.width, color),
        );
    }

    fn path(&self, points: &[(f32, f32)], closed: bool) {
        self.path_with_color(points, closed, self.color);
    }

    fn path_with_color(&self, points: &[(f32, f32)], closed: bool, color: Color32) {
        if points.len() < 2 {
            return;
        }
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.plot(x, y)).collect();
        let stroke = Stroke::new(self.stroke.width, color);
        let shape = if closed {
            Shape::closed_line(points, stroke)
        } else {
            Shape::line(points, stroke)
        };
        self.painter.add(shape);
    }

    fn fill_convex(&self, points: &[(f32, f32)]) {
        if points.len() < 3 {
            return;
        }
        let points: Vec<Pos2> = points.iter().map(|&(x, y)| self.plot(x, y)).collect();
        self.painter
            .add(Shape::convex_polygon(points, self.color, Stroke::NONE));
    }

    fn plot(&self, x: f32, y: f32) -> Pos2 {
        self.geometry.point(x, y)
    }

    fn rect(&self, x1: f32, y1: f32, x2: f32, y2: f32) {
        let rect = Rect::from_two_pos(self.plot(x1, y1), self.plot(x2, y2));
        self.painter
            .rect_stroke(rect, 0.0, self.stroke, StrokeKind::Inside);
    }

    fn fill_rect(&self, x1: f32, y1: f32, x2: f32, y2: f32) {
        let rect = Rect::from_two_pos(self.plot(x1, y1), self.plot(x2, y2));
        self.painter.rect_filled(rect, 0.0, self.color);
    }

    fn circle(&self, x: f32, y: f32, radius: f32) {
        self.painter
            .circle_stroke(self.plot(x, y), radius * self.geometry.scale, self.stroke);
    }

    fn fill_circle(&self, x: f32, y: f32, radius: f32) {
        self.painter
            .circle_filled(self.plot(x, y), radius * self.geometry.scale, self.color);
    }

    fn ellipse(&self, x: f32, y: f32, rx: f32, ry: f32) {
        self.ellipse_with_color(x, y, rx, ry, self.color);
    }

    fn ellipse_with_color(&self, x: f32, y: f32, rx: f32, ry: f32, color: Color32) {
        self.painter.add(Shape::ellipse_stroke(
            self.plot(x, y),
            vec2(rx, ry) * self.geometry.scale,
            Stroke::new(self.stroke.width, color),
        ));
    }

    fn arrow_head(&self, tip_x: f32, tip_y: f32, dir_x: f32, dir_y: f32, size: f32) {
        let length = (dir_x * dir_x + dir_y * dir_y).sqrt();
        if !length.is_finite() || length <= f32::EPSILON {
            return;
        }
        let (dx, dy) = (dir_x / length, dir_y / length);
        let (nx, ny) = (-dy, dx);
        let back_x = tip_x - dx * size;
        let back_y = tip_y - dy * size;
        self.line(
            tip_x,
            tip_y,
            back_x + nx * size * 0.65,
            back_y + ny * size * 0.65,
        );
        self.line(
            tip_x,
            tip_y,
            back_x - nx * size * 0.65,
            back_y - ny * size * 0.65,
        );
    }

    fn paint(&self, icon: ToolIcon) {
        match icon {
            ToolIcon::Select => {
                let arrow = [
                    (5.5, 3.0),
                    (5.5, 19.0),
                    (9.8, 15.0),
                    (12.2, 20.7),
                    (14.9, 19.6),
                    (12.5, 14.1),
                    (18.2, 14.1),
                ];
                self.path(&arrow, true);
            }
            ToolIcon::Subselect => {
                let arrow = [
                    (7.0, 4.0),
                    (7.0, 18.5),
                    (10.4, 15.2),
                    (12.4, 20.0),
                    (14.5, 19.0),
                    (12.5, 14.3),
                    (17.3, 14.3),
                ];
                self.path(&arrow, true);
                self.fill_rect(3.0, 3.0, 5.0, 5.0);
                self.fill_rect(19.0, 3.0, 21.0, 5.0);
                self.fill_rect(19.0, 19.0, 21.0, 21.0);
            }
            ToolIcon::FreeTransform => {
                self.rect(4.0, 4.0, 20.0, 20.0);
                for (x, y) in [(4.0, 4.0), (20.0, 4.0), (4.0, 20.0), (20.0, 20.0)] {
                    self.fill_rect(x - 1.2, y - 1.2, x + 1.2, y + 1.2);
                }
            }
            ToolIcon::Lasso => {
                let loop_path = [
                    (7.0, 9.0),
                    (11.0, 4.5),
                    (16.0, 4.5),
                    (20.0, 8.0),
                    (19.5, 13.0),
                    (16.0, 17.0),
                    (11.0, 18.5),
                    (6.5, 16.0),
                    (4.5, 12.0),
                    (5.0, 9.5),
                ];
                self.path(&loop_path, true);
                self.path(&[(7.0, 16.5), (5.5, 18.5), (4.0, 21.0), (6.5, 20.5)], false);
            }
            ToolIcon::Rotate => {
                let start = 0.6;
                let end = 5.35;
                let points = arc_points(12.0, 12.0, 6.5, 6.5, start, end, 24);
                self.path(&points, false);
                let tip_x = 12.0 + 6.5 * end.cos();
                let tip_y = 12.0 + 6.5 * end.sin();
                self.arrow_head(tip_x, tip_y, -end.sin(), end.cos(), 2.4);
            }
            ToolIcon::Scale => {
                self.line(6.0, 18.0, 18.0, 6.0);
                self.arrow_head(5.0, 19.0, -1.0, 1.0, 2.4);
                self.arrow_head(19.0, 5.0, 1.0, -1.0, 2.4);
            }
            ToolIcon::Pivot => {
                self.line(3.0, 12.0, 21.0, 12.0);
                self.line(12.0, 3.0, 12.0, 21.0);
                self.circle(12.0, 12.0, 3.5);
                self.fill_circle(12.0, 12.0, 1.2);
            }
            ToolIcon::Pen => {
                let nib = [
                    (5.5, 18.5),
                    (8.0, 9.5),
                    (15.0, 4.5),
                    (19.5, 9.0),
                    (15.0, 16.0),
                ];
                self.path(&nib, true);
                self.line(6.5, 17.5, 14.5, 9.5);
                self.circle(15.2, 8.8, 1.4);
            }
            ToolIcon::Pencil => {
                let body = [
                    (5.0, 19.0),
                    (6.8, 15.2),
                    (15.2, 6.8),
                    (18.2, 9.8),
                    (11.0, 17.0),
                    (7.2, 19.2),
                ];
                self.path(&body, true);
                self.line(13.2, 8.8, 16.2, 11.8);
            }
            ToolIcon::Brush => {
                self.line(4.0, 4.0, 12.0, 12.0);
                self.line(5.5, 2.5, 13.5, 10.5);
                self.line(10.0, 13.5, 13.5, 10.0);
                let head = [
                    (12.0, 12.0),
                    (16.0, 14.0),
                    (19.0, 18.0),
                    (20.0, 20.0),
                    (17.0, 20.0),
                    (13.0, 16.0),
                ];
                self.path(&head, true);
            }
            ToolIcon::Line => {
                self.line(5.0, 19.0, 19.0, 5.0);
                self.fill_circle(5.0, 19.0, 1.3);
                self.fill_circle(19.0, 5.0, 1.3);
            }
            ToolIcon::Rectangle => {
                self.rect(5.0, 6.0, 19.0, 18.0);
            }
            ToolIcon::Ellipse => {
                self.ellipse(12.0, 12.0, 8.0, 6.0);
            }
            ToolIcon::Polygon => {
                let polygon = [
                    (12.0, 4.0),
                    (19.0, 9.0),
                    (17.0, 18.0),
                    (7.0, 18.0),
                    (5.0, 9.0),
                ];
                self.path(&polygon, true);
            }
            ToolIcon::Text => {
                self.line(5.5, 5.0, 18.5, 5.0);
                self.line(12.0, 5.0, 12.0, 19.5);
                self.line(8.5, 19.5, 15.5, 19.5);
            }
            ToolIcon::Eraser => {
                let body = [(6.0, 14.0), (14.0, 6.0), (20.0, 12.0), (12.0, 20.0)];
                self.path(&body, true);
                self.line(9.5, 10.5, 15.5, 16.5);
            }
            ToolIcon::Bezier => {
                let curve = bezier_points((4.0, 18.0), (8.0, 4.0), (16.0, 20.0), (20.0, 6.0), 16);
                self.path(&curve, false);
                let guide = with_alpha(self.color, 0.55);
                self.line_with_color(4.0, 18.0, 8.0, 4.0, guide);
                self.line_with_color(20.0, 6.0, 16.0, 20.0, guide);
                self.fill_circle(4.0, 18.0, 1.4);
                self.fill_circle(20.0, 6.0, 1.4);
                self.circle(8.0, 4.0, 1.2);
                self.circle(16.0, 20.0, 1.2);
            }
            ToolIcon::FillBucket => {
                let bucket = [(5.0, 10.0), (7.0, 19.0), (13.0, 19.0), (15.0, 10.0)];
                self.path(&bucket, true);
                let handle = arc_points(10.0, 10.0, 5.0, 4.0, PI, TAU, 12);
                self.path(&handle, false);
                self.fill_convex(&[(19.0, 12.5), (20.5, 16.5), (17.5, 16.5)]);
                self.fill_circle(19.0, 17.5, 2.0);
            }
            ToolIcon::InkBottle => {
                self.line(9.0, 3.0, 15.0, 3.0);
                self.line(10.0, 3.0, 10.0, 7.0);
                self.line(14.0, 3.0, 14.0, 7.0);
                self.rect(7.0, 7.0, 17.0, 20.0);
                self.line(8.0, 14.0, 16.0, 14.0);
                self.fill_circle(12.0, 16.5, 2.0);
            }
            ToolIcon::Eyedropper => {
                self.ellipse(16.0, 8.0, 3.2, 3.2);
                self.line(13.5, 10.5, 5.0, 19.0);
                self.line(15.2, 12.2, 6.7, 20.7);
                self.line(12.5, 13.5, 15.0, 11.0);
                self.fill_convex(&[(4.0, 20.0), (5.2, 17.3), (6.8, 18.8)]);
            }
            ToolIcon::Gradient => {
                self.rect(4.0, 4.0, 20.0, 20.0);
                for (y, alpha) in [(8.0, 1.0), (11.0, 0.7), (14.0, 0.45), (17.0, 0.25)] {
                    let color = with_alpha(self.color, alpha);
                    self.line_with_color(6.0, y, 18.0, y, color);
                }
            }
            ToolIcon::SwapColors => {
                self.rect(4.0, 4.0, 10.0, 10.0);
                self.rect(14.0, 14.0, 20.0, 20.0);
                self.line(8.0, 16.0, 16.0, 8.0);
                self.arrow_head(16.0, 8.0, 1.0, -1.0, 2.0);
                self.arrow_head(8.0, 16.0, -1.0, 1.0, 2.0);
            }
            ToolIcon::NoColor => {
                self.rect(5.0, 5.0, 19.0, 19.0);
                self.line(4.5, 19.5, 19.5, 4.5);
            }
            ToolIcon::Hand => {
                let palm = [
                    (7.0, 12.0),
                    (7.0, 18.5),
                    (9.0, 20.5),
                    (15.0, 20.5),
                    (18.0, 18.0),
                    (18.0, 12.0),
                ];
                self.path(&palm, false);
                self.line(8.5, 12.0, 8.5, 7.0);
                self.line(11.5, 12.0, 11.5, 5.0);
                self.line(14.5, 12.0, 14.5, 6.0);
                self.line(17.0, 12.0, 17.0, 8.5);
                self.line(7.0, 15.0, 4.5, 12.8);
            }
            ToolIcon::ZoomIn => {
                self.circle(10.5, 10.5, 5.8);
                self.line(15.0, 15.0, 19.5, 19.5);
                self.line(7.8, 10.5, 13.2, 10.5);
                self.line(10.5, 7.8, 10.5, 13.2);
            }
            ToolIcon::ZoomOut => {
                self.circle(10.5, 10.5, 5.8);
                self.line(15.0, 15.0, 19.5, 19.5);
                self.line(7.8, 10.5, 13.2, 10.5);
            }
            ToolIcon::FitStage => {
                self.path(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)], false);
                self.path(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)], false);
                self.path(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)], false);
                self.path(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)], false);
                self.rect(9.0, 9.0, 15.0, 15.0);
            }
            ToolIcon::ActualSize => {
                self.rect(3.5, 7.0, 9.5, 13.0);
                self.rect(14.5, 7.0, 20.5, 13.0);
                self.line(10.5, 9.2, 13.5, 9.2);
                self.line(10.5, 11.0, 13.5, 11.0);
            }
            ToolIcon::Grid => {
                self.rect(4.0, 4.0, 20.0, 20.0);
                self.line(9.33, 4.0, 9.33, 20.0);
                self.line(14.67, 4.0, 14.67, 20.0);
                self.line(4.0, 9.33, 20.0, 9.33);
                self.line(4.0, 14.67, 20.0, 14.67);
            }
            ToolIcon::Ruler => {
                self.rect(3.0, 8.0, 21.0, 16.0);
                self.line(6.0, 8.0, 6.0, 11.0);
                self.line(9.0, 8.0, 9.0, 10.0);
                self.line(12.0, 8.0, 12.0, 11.0);
                self.line(15.0, 8.0, 15.0, 10.0);
                self.line(18.0, 8.0, 18.0, 11.0);
            }
            ToolIcon::Snap => {
                let arc = arc_points(12.0, 8.0, 6.0, 6.0, PI, TAU, 16);
                self.path(&arc, false);
                self.line(6.0, 8.0, 6.0, 19.0);
                self.line(18.0, 8.0, 18.0, 19.0);
                self.line(6.0, 19.0, 8.5, 19.0);
                self.line(15.5, 19.0, 18.0, 19.0);
            }
            ToolIcon::Symbol => {
                self.rect(4.0, 4.0, 20.0, 20.0);
                self.fill_convex(&[(12.0, 7.0), (17.0, 12.0), (12.0, 17.0), (7.0, 12.0)]);
            }
            ToolIcon::MovieClip => {
                self.rect(4.0, 4.0, 20.0, 20.0);
                for y in [8.0, 12.0, 16.0] {
                    self.fill_rect(5.2, y - 0.9, 7.0, y + 0.9);
                    self.fill_rect(17.0, y - 0.9, 18.8, y + 0.9);
                }
                self.path(&[(10.0, 8.8), (15.0, 12.0), (10.0, 15.2)], true);
            }
            ToolIcon::Graphic => {
                self.rect(4.0, 5.0, 20.0, 19.0);
                self.fill_circle(9.0, 9.0, 1.8);
                self.path(
                    &[
                        (5.5, 17.5),
                        (9.5, 12.5),
                        (12.5, 15.5),
                        (15.5, 11.5),
                        (18.5, 15.5),
                    ],
                    false,
                );
            }
            ToolIcon::Group => {
                self.rect(5.0, 5.0, 14.0, 14.0);
                self.rect(10.0, 10.0, 19.0, 19.0);
            }
            ToolIcon::Ungroup => {
                self.rect(5.0, 5.0, 14.0, 14.0);
                self.rect(10.0, 10.0, 19.0, 19.0);
                self.line(4.0, 20.0, 20.0, 4.0);
            }
            ToolIcon::Keyframe => {
                self.fill_circle(12.0, 12.0, 4.8);
            }
            ToolIcon::BlankKeyframe => {
                self.circle(12.0, 12.0, 4.8);
            }
            ToolIcon::OnionSkin => {
                let dim = with_alpha(self.color, 0.35);
                let mid = with_alpha(self.color, 0.65);
                self.ellipse_with_color(7.5, 12.0, 4.3, 6.2, dim);
                self.ellipse_with_color(12.0, 12.0, 4.3, 6.2, mid);
                self.ellipse(16.5, 12.0, 4.3, 6.2);
            }
            ToolIcon::Bone => {
                self.line(8.3, 15.7, 15.7, 8.3);
                self.circle(6.5, 17.5, 2.5);
                self.circle(17.5, 6.5, 2.5);
            }
            ToolIcon::Camera => {
                self.rect(4.0, 8.0, 20.0, 18.0);
                self.circle(12.0, 13.0, 3.4);
                self.path(&[(9.0, 8.0), (10.0, 5.0), (14.0, 5.0), (15.0, 8.0)], false);
            }
            ToolIcon::Mask => {
                self.rect(4.0, 4.0, 16.0, 16.0);
                self.ellipse_with_color(14.0, 14.0, 6.0, 5.0, with_alpha(self.color, 0.65));
            }
        }
    }
}

fn with_alpha(color: Color32, alpha: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let alpha = (f32::from(a) * alpha.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

fn arc_points(
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    start: f32,
    end: f32,
    steps: usize,
) -> Vec<(f32, f32)> {
    let steps = steps.max(2);
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let angle = start + (end - start) * t;
            (cx + rx * angle.cos(), cy + ry * angle.sin())
        })
        .collect()
}

fn bezier_points(
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    steps: usize,
) -> Vec<(f32, f32)> {
    let steps = steps.max(2);
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * start.0
                + 3.0 * u * u * t * control_a.0
                + 3.0 * u * t * t * control_b.0
                + t * t * t * end.0;
            let y = u * u * u * start.1
                + 3.0 * u * u * t * control_a.1
                + 3.0 * u * t * t * control_b.1
                + t * t * t * end.1;
            (x, y)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Primitive;
    use egui::{Context, RawInput, pos2};
    use std::collections::BTreeSet;

    fn valid_rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(24.0, 24.0))
    }

    fn painted_shapes(icon: ToolIcon, rect: Rect) -> Vec<Rect> {
        let ctx = Context::default();
        let output = ctx.run_ui(RawInput::default(), |ui| {
            icon.paint(ui.painter(), rect, Color32::WHITE);
        });
        let bounds = output
            .shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect())
            .collect();
        output.drop_without_applying_deltas();
        bounds
    }

    fn triangles(icon: ToolIcon, rect: Rect) -> usize {
        let ctx = Context::default();
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            icon.paint(ui.painter(), rect, Color32::WHITE);
        });
        let primitives = ctx.tessellate(std::mem::take(&mut output.shapes), 1.0);
        output.drop_without_applying_deltas();
        primitives
            .iter()
            .filter_map(|primitive| match &primitive.primitive {
                Primitive::Mesh(mesh) => Some(mesh.indices.len() / 3),
                Primitive::Callback(_) | Primitive::Clear(_) => None,
            })
            .sum()
    }

    #[test]
    fn all_icon_ids_are_unique_and_non_empty() {
        assert_eq!(ToolIcon::ALL.len(), 42);
        let mut ids = BTreeSet::new();
        for icon in ToolIcon::ALL {
            assert!(!icon.id().is_empty());
            assert!(icon.id().is_ascii());
            assert!(ids.insert(icon.id()), "duplicate id {}", icon.id());
        }
        assert_eq!(ids.len(), 42);
    }

    #[test]
    fn all_icon_labels_are_non_empty() {
        for icon in ToolIcon::ALL {
            assert!(!icon.label().is_empty());
        }
    }

    #[test]
    fn all_icons_paint_at_supported_sizes() {
        let ctx = Context::default();
        for icon in ToolIcon::ALL {
            for size in [16.0_f32, 18.0, 20.0, 24.0, 28.0, 32.0] {
                let rect = Rect::from_min_size(Pos2::ZERO, vec2(size, size));
                let mut output = ctx.run_ui(RawInput::default(), |ui| {
                    icon.paint(ui.painter(), rect, Color32::WHITE);
                });
                let primitives = ctx.tessellate(std::mem::take(&mut output.shapes), 1.0);
                output.drop_without_applying_deltas();
                let count: usize = primitives
                    .iter()
                    .filter_map(|primitive| match &primitive.primitive {
                        Primitive::Mesh(mesh) => Some(mesh.indices.len() / 3),
                        Primitive::Callback(_) | Primitive::Clear(_) => None,
                    })
                    .sum();
                assert!(count > 0, "{} at {size} painted nothing", icon.id());
            }
        }
    }

    #[test]
    fn icon_geometry_maps_non_square_rect_centered() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(48.0, 24.0));
        let geometry = IconGeometry::new(rect).expect("valid rect");
        assert!((geometry.scale - 1.0).abs() < f32::EPSILON);
        assert!((geometry.point(0.0, 0.0) - pos2(22.0, 20.0)).length() < 0.001);
        assert!((geometry.point(24.0, 24.0) - pos2(46.0, 44.0)).length() < 0.001);
        assert!((geometry.point(12.0, 12.0) - rect.center()).length() < 0.001);
    }

    #[test]
    fn icon_geometry_rejects_zero_negative_and_non_finite_rects() {
        let invalid = [
            Rect::from_min_size(Pos2::ZERO, vec2(0.0, 24.0)),
            Rect::from_min_size(Pos2::ZERO, vec2(24.0, 0.0)),
            Rect::from_min_size(pos2(10.0, 10.0), vec2(-24.0, 24.0)),
            Rect::from_min_size(pos2(10.0, 10.0), vec2(24.0, -24.0)),
            Rect::from_min_size(pos2(f32::NAN, 0.0), vec2(24.0, 24.0)),
            Rect::from_min_size(Pos2::ZERO, vec2(f32::INFINITY, 24.0)),
        ];
        for rect in invalid {
            assert!(IconGeometry::new(rect).is_none(), "{rect:?}");
            for icon in ToolIcon::ALL {
                let ctx = Context::default();
                let output = ctx.run_ui(RawInput::default(), |ui| {
                    icon.paint(ui.painter(), rect, Color32::WHITE);
                });
                assert!(output.shapes.is_empty());
                output.drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn painted_icons_stay_inside_their_rect() {
        for icon in ToolIcon::ALL {
            for size in [16.0_f32, 24.0, 32.0] {
                let rect = Rect::from_min_size(pos2(17.0, 23.0), vec2(size, size));
                for bound in painted_shapes(icon, rect) {
                    assert!(
                        bound.min.x >= rect.min.x - 0.01
                            && bound.min.y >= rect.min.y - 0.01
                            && bound.max.x <= rect.max.x + 0.01
                            && bound.max.y <= rect.max.y + 0.01,
                        "{} at {size} escaped {rect:?}: {bound:?}",
                        icon.id()
                    );
                }
            }
        }
    }

    #[test]
    fn painted_icons_are_independent_of_absolute_position() {
        for icon in ToolIcon::ALL {
            let origin = Rect::from_min_size(pos2(0.0, 0.0), vec2(24.0, 24.0));
            let shifted = Rect::from_min_size(pos2(137.0, -42.0), vec2(24.0, 24.0));
            let a = painted_shapes(icon, origin);
            let b = painted_shapes(icon, shifted);
            assert_eq!(a.len(), b.len(), "{} shape count", icon.id());
            for (a, b) in a.iter().zip(&b) {
                assert!((a.width() - b.width()).abs() < 0.01);
                assert!((a.height() - b.height()).abs() < 0.01);
                assert!((b.min.x - a.min.x - 137.0).abs() < 0.01);
                assert!((b.min.y - a.min.y + 42.0).abs() < 0.01);
            }
        }
    }

    #[test]
    fn every_icon_produces_mesh_triangles() {
        for icon in ToolIcon::ALL {
            assert!(triangles(icon, valid_rect()) > 0, "{}", icon.id());
        }
    }
}
