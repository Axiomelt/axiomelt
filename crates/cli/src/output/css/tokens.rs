//! CSS value formatting for resolved tokens.

use tokenfoundry_core::ast::{
    resolve::{
        ResolvedColor, ResolvedCubicBezier, ResolvedDimension, ResolvedDuration,
        ResolvedFontFamily, ResolvedShadowLayer, ResolvedStrokeStyle, ResolvedValue,
    },
    types::{
        color::ColorSpace,
        dimension::DimensionUnit,
        duration::DurationUnit,
        stroke_style::{LineCap, StrokeKeyword},
    },
};

/// Returns suffixes and values; an empty suffix denotes the token's own variable.
pub(crate) fn value_to_css(
    value: &ResolvedValue,
    expand: bool,
) -> Result<Vec<(String, String)>, String> {
    let single = |value: String| vec![(String::new(), value)];
    let fields = |values: Vec<(&str, String)>| {
        values
            .into_iter()
            .map(|(name, value)| (format!("--{name}"), value))
            .collect()
    };

    Ok(match value {
        ResolvedValue::Color(v) => single(color_to_css(v)),
        ResolvedValue::Dimension(v) => single(dimension(v)),
        ResolvedValue::Number(v) => single(v.0.to_string()),
        ResolvedValue::Duration(v) => single(duration(v)),
        ResolvedValue::CubicBezier(v) => single(bezier(v)),
        ResolvedValue::FontFamily(v) => single(font_family(v)?),
        ResolvedValue::FontWeight(v) => single(v.0.to_string()),
        ResolvedValue::StrokeStyle(ResolvedStrokeStyle::Keyword(v)) => {
            single(stroke_keyword(*v).into())
        }
        ResolvedValue::StrokeStyle(ResolvedStrokeStyle::Dashed(v)) => fields(vec![
            ("dash-array", dash_array(&v.dash_array)),
            ("line-cap", line_cap(v.line_cap).into()),
        ]),
        ResolvedValue::Border(v) => {
            if !expand {
                if let ResolvedStrokeStyle::Keyword(style) = &v.style {
                    if v.width.value < 0.0 {
                        return Err("CSS border width cannot be negative; enable expandComposites to emit the individual values".into());
                    }
                    return Ok(single(format!(
                        "{} {} {}",
                        dimension(&v.width),
                        stroke_keyword(*style),
                        color_to_css(&v.color)
                    )));
                }
            }
            let mut result = fields(vec![
                ("color", color_to_css(&v.color)),
                ("width", dimension(&v.width)),
            ]);
            match &v.style {
                ResolvedStrokeStyle::Keyword(style) => {
                    result.push(("--style".into(), stroke_keyword(*style).into()));
                }
                ResolvedStrokeStyle::Dashed(style) => {
                    result.push(("--style--dash-array".into(), dash_array(&style.dash_array)));
                    result.push(("--style--line-cap".into(), line_cap(style.line_cap).into()));
                }
            }
            result
        }
        ResolvedValue::Shadow(v) if !expand => {
            if v.layers.iter().any(|layer| layer.blur.value < 0.0) {
                return Err("CSS box-shadow blur cannot be negative; enable expandComposites to emit the individual values".into());
            }
            single(
                v.layers
                    .iter()
                    .map(shadow_layer)
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
        ResolvedValue::Shadow(v) => {
            let mut result = Vec::new();
            for (index, layer) in v.layers.iter().enumerate() {
                for (field, value) in [
                    ("color", color_to_css(&layer.color)),
                    ("offset-x", dimension(&layer.offset_x)),
                    ("offset-y", dimension(&layer.offset_y)),
                    ("blur", dimension(&layer.blur)),
                    ("spread", dimension(&layer.spread)),
                    ("inset", layer.inset.to_string()),
                ] {
                    result.push((format!("--{index}--{field}"), value));
                }
            }
            result
        }
        ResolvedValue::Transition(v) if !expand => {
            if v.duration.value < 0.0 {
                return Err("CSS transition duration cannot be negative; enable expandComposites to emit the individual values".into());
            }
            single(format!(
                "{} {} {}",
                duration(&v.duration),
                bezier(&v.timing_function),
                duration(&v.delay)
            ))
        }
        ResolvedValue::Transition(v) => fields(vec![
            ("duration", duration(&v.duration)),
            ("delay", duration(&v.delay)),
            ("timing-function", bezier(&v.timing_function)),
        ]),
        ResolvedValue::Gradient(v) => {
            let mut result = Vec::new();
            for (index, stop) in v.stops.iter().enumerate() {
                result.push((format!("--{index}--color"), color_to_css(&stop.color)));
                result.push((
                    format!("--{index}--position"),
                    format!("{}%", stop.position * 100.0),
                ));
            }
            result
        }
        ResolvedValue::Typography(v) => fields(vec![
            ("font-family", font_family(&v.font_family)?),
            ("font-size", dimension(&v.font_size)),
            ("font-weight", v.font_weight.0.to_string()),
            ("letter-spacing", dimension(&v.letter_spacing)),
            ("line-height", v.line_height.0.to_string()),
        ]),
    })
}

fn dimension(value: &ResolvedDimension) -> String {
    let unit = match value.unit {
        DimensionUnit::Px => "px",
        DimensionUnit::Rem => "rem",
    };
    format!("{}{unit}", value.value)
}

fn duration(value: &ResolvedDuration) -> String {
    let unit = match value.unit {
        DurationUnit::S => "s",
        DurationUnit::Ms => "ms",
    };
    format!("{}{unit}", value.value)
}

fn bezier(value: &ResolvedCubicBezier) -> String {
    let [x1, y1, x2, y2] = value.0;
    format!("cubic-bezier({x1}, {y1}, {x2}, {y2})")
}

fn font_family(value: &ResolvedFontFamily) -> Result<String, String> {
    value
        .0
        .iter()
        .map(|name| {
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "serif"
                    | "sans-serif"
                    | "monospace"
                    | "cursive"
                    | "fantasy"
                    | "system-ui"
                    | "ui-serif"
                    | "ui-sans-serif"
                    | "ui-monospace"
                    | "ui-rounded"
                    | "math"
                    | "emoji"
                    | "fangsong"
            ) {
                return Ok(name.clone());
            }
            let mut quoted = String::from("\"");
            for ch in name.chars() {
                match ch {
                    '\0' => {
                        return Err(
                            "font family contains a NUL character that CSS cannot represent".into(),
                        );
                    }
                    '"' | '\\' => {
                        quoted.push('\\');
                        quoted.push(ch);
                    }
                    c if c.is_control() => quoted.push_str(&format!("\\{:x} ", c as u32)),
                    c => quoted.push(c),
                }
            }
            quoted.push('"');
            Ok(quoted)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|names| names.join(", "))
}

fn stroke_keyword(value: StrokeKeyword) -> &'static str {
    match value {
        StrokeKeyword::Solid => "solid",
        StrokeKeyword::Dashed => "dashed",
        StrokeKeyword::Dotted => "dotted",
        StrokeKeyword::Double => "double",
        StrokeKeyword::Groove => "groove",
        StrokeKeyword::Ridge => "ridge",
        StrokeKeyword::Outset => "outset",
        StrokeKeyword::Inset => "inset",
    }
}

fn line_cap(value: LineCap) -> &'static str {
    match value {
        LineCap::Round => "round",
        LineCap::Butt => "butt",
        LineCap::Square => "square",
    }
}

fn dash_array(value: &[ResolvedDimension]) -> String {
    value.iter().map(dimension).collect::<Vec<_>>().join(" ")
}

fn shadow_layer(layer: &ResolvedShadowLayer) -> String {
    format!(
        "{}{} {} {} {} {}",
        if layer.inset { "inset " } else { "" },
        dimension(&layer.offset_x),
        dimension(&layer.offset_y),
        dimension(&layer.blur),
        dimension(&layer.spread),
        color_to_css(&layer.color)
    )
}

pub(crate) fn color_to_css(color: &ResolvedColor) -> String {
    let (function, color_space, percent_components) = match color.color_space {
        ColorSpace::Hsl => ("hsl", None, true),
        ColorSpace::Hwb => ("hwb", None, true),
        ColorSpace::Lab => ("lab", None, false),
        ColorSpace::Lch => ("lch", None, false),
        ColorSpace::Oklab => ("oklab", None, false),
        ColorSpace::Oklch => ("oklch", None, false),
        ColorSpace::Srgb
        | ColorSpace::SrgbLinear
        | ColorSpace::DisplayP3
        | ColorSpace::A98Rgb
        | ColorSpace::ProphotoRgb
        | ColorSpace::Rec2020
        | ColorSpace::XyzD65
        | ColorSpace::XyzD50 => ("color", Some(color.color_space.as_str()), false),
    };

    let components = color
        .components
        .iter()
        .enumerate()
        .map(|(index, component)| match component {
            Some(value) if percent_components && index > 0 => format!("{value}%"),
            Some(value) => value.to_string(),
            None => "none".to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ");
    let space = color_space
        .map(|space| format!("{space} "))
        .unwrap_or_default();
    let alpha = if color.alpha == 1.0 {
        String::new()
    } else {
        format!(" / {}", color.alpha)
    };

    format!("{function}({space}{components}{alpha})")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(space: ColorSpace, components: [Option<f64>; 3], alpha: f64) -> ResolvedColor {
        ResolvedColor {
            color_space: space,
            components,
            alpha,
            hex: None,
        }
    }

    #[test]
    fn css_color_syntax_covers_every_supported_color_space() {
        let cases = [
            (ColorSpace::Srgb, "color(srgb 0.5 0.25 0.75)"),
            (ColorSpace::SrgbLinear, "color(srgb-linear 0.5 0.25 0.75)"),
            (ColorSpace::Hsl, "hsl(0.5 0.25% 0.75%)"),
            (ColorSpace::Hwb, "hwb(0.5 0.25% 0.75%)"),
            (ColorSpace::Lab, "lab(0.5 0.25 0.75)"),
            (ColorSpace::Lch, "lch(0.5 0.25 0.75)"),
            (ColorSpace::Oklab, "oklab(0.5 0.25 0.75)"),
            (ColorSpace::Oklch, "oklch(0.5 0.25 0.75)"),
            (ColorSpace::DisplayP3, "color(display-p3 0.5 0.25 0.75)"),
            (ColorSpace::A98Rgb, "color(a98-rgb 0.5 0.25 0.75)"),
            (ColorSpace::ProphotoRgb, "color(prophoto-rgb 0.5 0.25 0.75)"),
            (ColorSpace::Rec2020, "color(rec2020 0.5 0.25 0.75)"),
            (ColorSpace::XyzD65, "color(xyz-d65 0.5 0.25 0.75)"),
            (ColorSpace::XyzD50, "color(xyz-d50 0.5 0.25 0.75)"),
        ];
        for (space, expected) in cases {
            assert_eq!(
                color_to_css(&color(space, [Some(0.5), Some(0.25), Some(0.75)], 1.0)),
                expected
            );
        }
    }

    #[test]
    fn preserves_missing_components_alpha_and_color_space_instead_of_hex_fallback() {
        let mut value = color(ColorSpace::Hsl, [None, Some(50.0), None], 0.4);
        value.hex = Some("#123456".to_string());
        assert_eq!(color_to_css(&value), "hsl(none 50% none / 0.4)");
        assert_eq!(
            color_to_css(&color(
                ColorSpace::DisplayP3,
                [Some(1.0), None, Some(0.0)],
                0.0
            )),
            "color(display-p3 1 none 0 / 0)"
        );
    }
}
