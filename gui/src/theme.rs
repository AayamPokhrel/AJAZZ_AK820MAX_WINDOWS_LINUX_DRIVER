//! Design system tokens, WCAG 2.2 contrast validation, and EN/zh-CN localization.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke};
use crate::engine::text::FontSpec;
use crate::engine::widgets::{UiContext, UiPalette};

static CHINESE_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_chinese(enabled: bool) {
    CHINESE_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn is_chinese() -> bool {
    CHINESE_ENABLED.load(Ordering::Relaxed)
}

/// Convert UiContext appearance flags into our calibrated Apple Liquid Glass palette.
pub fn build_palette(dark: bool, solid: bool, reduce_motion: bool) -> UiPalette {
    let mut pal = if dark {
        UiPalette::glass_dark()
    } else {
        UiPalette::glass_light()
    };
    pal.solid = solid;
    pal.reduce_motion = reduce_motion;
    if solid {
        pal.text_on_accent = Color32::WHITE;
    }
    pal
}

pub fn accent(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(10, 132, 255)
    } else {
        Color32::from_rgb(0, 122, 255)
    }
}

pub fn ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(245, 248, 253)
    } else {
        Color32::from_rgb(14, 20, 31)
    }
}

pub fn secondary(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(184, 198, 222)
    } else {
        Color32::from_rgb(56, 70, 92)
    }
}

pub fn muted(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(148, 164, 194)
    } else {
        Color32::from_rgb(82, 98, 122)
    }
}

pub fn danger_ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(255, 138, 128)
    } else {
        Color32::from_rgb(168, 34, 26)
    }
}

pub fn success_ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(92, 232, 132)
    } else {
        Color32::from_rgb(20, 124, 52)
    }
}

pub fn warning_ink(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(255, 198, 86)
    } else {
        Color32::from_rgb(162, 82, 0)
    }
}

pub fn hairline(dark: bool, solid: bool) -> Color32 {
    if solid {
        if dark {
            Color32::from_rgb(76, 88, 112)
        } else {
            Color32::from_rgb(164, 176, 198)
        }
    } else if dark {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_black_alpha(20)
    }
}

/// Draw crisp section title + bottom separator directly using `DrawList`.
pub fn section_heading(ui: &mut UiContext, pos: Pos2, _w: f32, title: &str) -> f32 {
    ui.draw.text(
        pos,
        Align2::LEFT_TOP,
        tr(title),
        FontSpec::section(15.5),
        ui.palette.text_primary,
    );
    26.0
}

pub fn hint_label(ui: &mut UiContext, pos: Pos2, text: &str, max_w: f32) -> f32 {
    let translated = tr(text);
    let sz = ui
        .text
        .measure(translated, FontSpec::caption(12.5), Some(max_w));
    ui.draw.text_wrapped(
        pos,
        Align2::LEFT_TOP,
        translated,
        FontSpec::caption(12.5),
        ui.palette.text_secondary,
        max_w,
    );
    sz.y + 4.0
}

pub fn keycap_frame_fill(dark: bool, solid: bool) -> Color32 {
    match (dark, solid) {
        (true, true) => Color32::from_rgb(38, 44, 56),
        (true, false) => Color32::from_rgba_unmultiplied(32, 39, 52, 224),
        (false, true) => Color32::from_rgb(245, 247, 251),
        (false, false) => Color32::from_rgba_unmultiplied(248, 250, 254, 232),
    }
}

pub fn keyboard_chassis_fill(dark: bool, solid: bool) -> Color32 {
    match (dark, solid) {
        (true, true) => Color32::from_rgb(20, 24, 32),
        (true, false) => Color32::from_rgba_unmultiplied(16, 20, 30, 232),
        (false, true) => Color32::from_rgb(218, 224, 235),
        (false, false) => Color32::from_rgba_unmultiplied(226, 233, 244, 224),
    }
}

pub fn keyboard_plate_fill(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(10, 12, 18)
    } else {
        Color32::from_rgb(44, 50, 62)
    }
}

/// WCAG 2.2 Relative Luminance `L` (`0.0` black .. `1.0` white).
pub fn wcag_luminance(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_linear_rgba();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG 2.2 Contrast Ratio `(L_hi + 0.05) / (L_lo + 0.05)`.
pub fn wcag_contrast(fg: Color32, bg: Color32) -> f32 {
    let l1 = wcag_luminance(fg);
    let l2 = wcag_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Alpha-composite a translucent glass tint over a sample backdrop color.
pub fn wcag_composite(tint: Color32, alpha: f32, bg: Color32) -> Color32 {
    let a = alpha.clamp(0.0, 1.0);
    let blend = |f: u8, b: u8| -> u8 {
        ((f as f32 * a) + (b as f32 * (1.0 - a)))
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        blend(tint.r, bg.r),
        blend(tint.g, bg.g),
        blend(tint.b, bg.b),
    )
}

/// Draw subtle optical divider line inside solid / glass inspector groups.
pub fn hairline_divider(ui: &mut UiContext, y: f32, x0: f32, x1: f32) {
    let col = hairline(ui.palette.dark, ui.palette.solid);
    ui.draw.hline(x0..=x1, y, Stroke::new(1.0, col));
}

/// Compact pill status badge helper.
pub fn status_pill(ui: &mut UiContext, pos: Pos2, label: &str, dot_color: Color32) -> f32 {
    let txt = tr(label);
    let tw = ui.text.measure(txt, FontSpec::caption(12.0), Some(180.0)).x;
    let r = Rect::from_min_size(pos, vec2(tw + 26.0, 24.0));
    ui.glass_surface(
        r,
        12.0,
        crate::engine::paint::SurfaceKind::Pill,
        0.1,
        None,
    );
    ui.draw
        .circle_filled(pos2(r.min.x + 11.0, r.center().y), 3.6, dot_color);
    ui.draw.text(
        pos2(r.min.x + 20.0, r.center().y),
        Align2::LEFT_CENTER,
        txt,
        FontSpec::caption(12.0),
        ui.palette.text_primary,
    );
    r.width()
}

/// Runtime EN <-> Simplified Chinese UI localization dictionary.
pub fn tr(s: &str) -> &str {
    if !is_chinese() {
        return s;
    }
    match s {
        // Navigation tabs
        "Lighting" => "灯光",
        "Audio" => "音频",
        "Paint" => "绘制",
        "Keys" => "按键",
        "Device" => "设备",

        // Effect categories & actions
        "Effects" => "灯效",
        "Built-in" => "内置灯效",
        "Typing" => "打字响应",
        "Brightness" => "亮度",
        "Speed" => "速度",
        "Direction" => "方向",
        "Rainbow" => "彩虹色彩",
        "Color" => "颜色",
        "Apply to Keyboard" => "应用到键盘",
        "Lighting preview" => "灯效预览",
        "Preview paused" => "预览已暂停",
        "Press any key to preview" => "按下任意按键预览效果",
        "Left to right" => "从左到右",
        "Right to left" => "从右到左",

        // Built-in & typing effects
        "Static" => "常亮",
        "Off" => "关闭",
        "Breathe" => "呼吸",
        "Flowing light" => "流光溢彩",
        "Rainbow wave" => "彩虹波浪",
        "Rain" => "雨滴",
        "Ripple" => "涟漪",
        "Ripple (Keys)" => "按键涟漪",
        "Starlight" => "星光",
        "Shadow" => "踏雪无痕",
        "Flowers" => "繁花似锦",
        "Sine" => "正弦波",
        "Rising stream" => "川流不息",
        "Scanning" => "扫描",
        "Rotate" => "旋转",
        "Chaos roulette" => "混沌轮盘",
        "Shockwave" => "冲击波",
        "Heatmap" => "热力图",
        "Matrix rain" => "黑客帝国",
        "Crossfire" => "交叉火力",
        "Sparks" => "火花四溅",
        "Aurora" => "极光",

        // Audio studio
        "Visualizer" => "音频可视化",
        "Input" => "音频输入",
        "Desktop audio" => "桌面音频",
        "Microphone" => "麦克风",
        "Start Visualizer" => "启动可视化",
        "Stop Visualizer" => "停止可视化",
        "Keyboard style" => "键盘风格",
        "Color zones" => "色彩分区",
        "Morph speed" => "渐变速度",
        "Shuffle Gradient" => "随机渐变",
        "Sensitivity" => "灵敏度",
        "Advanced" => "高级设置",
        "Auto sensitivity" => "自动增益",
        "Bass boost" => "低音增强",
        "Noise floor" => "降噪阈值",
        "Beat flash" => "节拍闪烁",
        "Fullscreen graphic" => "全屏图形效果",
        "Party Fullscreen · F11" => "全屏派对模式 · F11",
        "Frequency spectrum" => "频谱分析",
        "Start the visualizer to see the spectrum" => "启动可视化后显示实时频谱",
        "Ripple tank" => "声波水池",
        "Classic meter" => "经典电平表",
        "Rainbow wave (Audio)" => "声控彩虹波",
        "Pulse glow" => "律动呼吸",
        "Spectrum bars" => "频谱柱状",
        "Horizontal" => "水平",
        "Vertical" => "垂直",
        "Center Out" => "中心扩散",
        "Edge In" => "边缘向内",

        // Party scenes
        "Chaos" => "混沌 Chaos",
        "Chaos 2" => "混沌 2",
        "Silk" => "丝绸流光",
        "Horizon" => "地平线",
        "Warp" => "曲速星际",

        // Custom key paint
        "Key selection" => "按键选取",
        "Click keys or drag to select a group" => "点击或框选一组按键上色",
        "Fill selected" => "填充选中",
        "Apply to Board" => "同步到键盘",
        "Clear all" => "清除全部",
        "Select all" => "全选",
        "Invert" => "反选",

        // Keys / Board
        "Layer" => "层",
        "Default" => "默认层",
        "Fn 1" => "Fn 1 层",
        "Fn 2" => "Fn 2 层",
        "Tap" => "轻触层",
        "Macro library" => "宏库",
        "Record" => "录制",
        "Stop" => "停止",
        "Profiles" => "配置文件",
        "Save" => "保存",
        "Load" => "加载",
        "Delete" => "删除",
        "Apply Onboard" => "写入板载",
        "Restore Fn 1" => "恢复 Fn 1",
        "Automatic backups" => "自动备份",

        // Device & Preferences
        "AJAZZ AK820 Max" => "黑爵 AK820 Max",
        "75% mechanical keyboard" => "75% 配列机械键盘",
        "USB Wired" => "USB 有线",
        "Wireless" => "2.4G / 蓝牙无线",
        "Connected" => "已连接",
        "Disconnected" => "未连接",
        "Sleep timer" => "休眠时间",
        "Calibration & Factory" => "校准与恢复",
        "Preferences" => "偏好设置",
        "Appearance" => "外观",
        "System" => "跟随系统",
        "Dark" => "深色",
        "Light" => "浅色",
        "Language" => "语言",
        "English" => "English",
        "中文" => "中文",
        "Reduce motion" => "减弱动态效果",
        "Reduce transparency" => "降低透明度",
        "Close to tray" => "关闭时最小化到托盘",
        "Launch at login" => "开机自启动",
        "Check for updates" => "检查更新",
        "Check now" => "立即检查",
        "Show" => "显示主窗口",
        "Quit" => "退出",

        // Chrome toolbar tooltips
        "Toggle sidebar" => "切换侧边栏",
        "Toggle appearance" => "切换深浅外观",
        "Toggle inspector" => "切换右侧面板",
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_glass_ink_contrast_on_neutral_backdrops() {
        // Clear lenses do not change the base color under their labels.
        for (dark, level) in [(true, 80), (false, 176)] {
            let palette = build_palette(dark, false, false);
            let bg = Color32::from_rgb(level, level, level);
            for ink in [palette.text_primary, palette.text_on_accent, palette.text_secondary] {
                assert!(wcag_contrast(ink, bg) >= 4.5);
            }
        }
    }

    #[test]
    fn solid_fallback_contrast_passes_all_tokens() {
        for dark in [false, true] {
            let p = build_palette(dark, true, false);
            assert!(wcag_contrast(p.text_primary, p.solid_sheet) >= 7.0);
            assert!(wcag_contrast(p.text_secondary, p.solid_sheet) >= 4.5);
            assert!(wcag_contrast(p.text_primary, p.solid_card) >= 4.5);
            assert!(wcag_contrast(p.text_on_accent, p.accent) >= 3.0);
        }
    }

    #[test]
    fn tr_translates_when_enabled() {
        set_chinese(false);
        assert_eq!(tr("Lighting"), "Lighting");
        set_chinese(true);
        assert_eq!(tr("Lighting"), "灯光");
        assert_eq!(tr("Apply to Keyboard"), "应用到键盘");
        set_chinese(false);
    }
}
