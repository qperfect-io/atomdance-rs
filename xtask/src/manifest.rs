//! Parse `enums.toml` into the manifest types consumed by the generators.

use serde::Deserialize;

/// Top-level deserialized form of `enums.toml`.
#[derive(Debug, Deserialize)]
pub struct Manifest {
    #[serde(rename = "enum")]
    pub enums: Vec<EnumSpec>,
}

#[derive(Debug, Deserialize)]
pub struct EnumSpec {
    pub name: String,
    #[serde(default = "default_repr")]
    pub repr: String,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
    /// Override the Python class name (default: `name`).
    #[serde(default)]
    pub python_name: Option<String>,
    /// Override the Julia enum name (default: `name`).
    #[serde(default)]
    pub julia_name: Option<String>,
    /// Emit a Rust type. `false` for enums whose Rust counterpart carries
    /// data (e.g. `Curve`, `Sensor`): only the wrappers get a generated enum.
    #[serde(default = "default_true")]
    pub rust: bool,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Deserialize)]
pub struct Variant {
    pub name: String,
    pub value: i64,
    #[serde(default)]
    pub doc: Option<String>,
    /// Override the Python variant identifier when SCREAMING_SNAKE conversion
    /// does not give the published name (e.g. `Smooth7` → `SMOOTH_7`).
    #[serde(default)]
    pub python_name: Option<String>,
    /// Override the Julia variant identifier when the PascalCase→snake_case
    /// conversion collides with a reserved word (e.g. `static_`, `default_`).
    #[serde(default)]
    pub julia_name: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_repr() -> String {
    "u32".to_string()
}

impl EnumSpec {
    pub fn python_class(&self) -> &str {
        self.python_name.as_deref().unwrap_or(&self.name)
    }

    pub fn julia_enum(&self) -> &str {
        self.julia_name.as_deref().unwrap_or(&self.name)
    }

    /// Validate that `default` (if set) references an actual variant, and
    /// that variant values are unique.
    pub fn validate(&self) -> Result<(), String> {
        if self.repr != "u32" && self.repr != "i32" {
            return Err(format!(
                "enum {}: repr must be \"u32\" or \"i32\", got {:?}",
                self.name, self.repr
            ));
        }
        if let Some(default) = &self.default
            && !self.variants.iter().any(|v| &v.name == default) {
                return Err(format!(
                    "enum {}: default = {:?} does not match any variant",
                    self.name, default
                ));
            }
        let mut seen = std::collections::HashSet::new();
        let mut last_value: Option<i64> = None;
        for v in &self.variants {
            if !seen.insert(v.value) {
                return Err(format!(
                    "enum {}: variant value {} used more than once",
                    self.name, v.value
                ));
            }
            if let Some(prev) = last_value
                && v.value <= prev {
                    return Err(format!(
                        "enum {}: variants must be declared in ascending value order \
                         (variant {} has value {}, after {}). \
                         PartialOrd/Ord are derived from declaration order.",
                        self.name, v.name, v.value, prev,
                    ));
                }
            last_value = Some(v.value);
        }
        Ok(())
    }
}

/// Convert a PascalCase identifier to SCREAMING_SNAKE_CASE (Python).
///
/// Inserts an underscore before every uppercase letter that follows a
/// lowercase letter or digit, then uppercases. `CubicInOut` → `CUBIC_IN_OUT`.
pub fn pascal_to_screaming_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            let prev = chars[i - 1];
            if prev.is_ascii_lowercase() || prev.is_ascii_digit() {
                out.push('_');
            }
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

/// Convert PascalCase to snake_case (Julia). `CubicInOut` → `cubic_in_out`.
pub fn pascal_to_snake(s: &str) -> String {
    pascal_to_screaming_snake(s).to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pascal_conversions() {
        assert_eq!(pascal_to_screaming_snake("CubicInOut"), "CUBIC_IN_OUT");
        assert_eq!(pascal_to_screaming_snake("Step"), "STEP");
        assert_eq!(pascal_to_screaming_snake("BottomLeft"), "BOTTOM_LEFT");
        assert_eq!(pascal_to_snake("CubicInOut"), "cubic_in_out");
        assert_eq!(pascal_to_snake("BottomLeft"), "bottom_left");
    }
}
