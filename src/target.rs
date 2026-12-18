//! Target facts for `when target.<fact> == value` conditions.
//!
//! The compiler builds for the machine it runs on unless `--target` names another, as a
//! cross build that writes C for that platform's toolchain does, so every target fact is
//! known before the program runs. A `when` whose condition the compiler cannot decide is
//! refused: there is no silent fallback to a default branch.

use crate::{
    diagnostic::Diagnostic,
    source::{SourceFile, Span},
    syntax::{Node, SyntaxKind as K},
};

/// One arm of a `when`: its condition, or `None` for the final `else`.
pub(crate) struct Arm<'a> {
    pub condition: Option<&'a Node>,
    pub body: &'a Node,
}

/// The arms of a `when`, with an `else if` chain flattened in source order.
pub(crate) fn arms(node: &Node) -> Vec<Arm<'_>> {
    let mut arms = vec![];
    let mut current = node;
    loop {
        if current.children.len() < 2 {
            break;
        }
        arms.push(Arm {
            condition: Some(&current.children[0]),
            body: &current.children[1],
        });
        match current.children.get(2) {
            Some(tail) if tail.kind == K::When => current = tail,
            Some(tail) => {
                arms.push(Arm {
                    condition: None,
                    body: tail,
                });
                break;
            }
            None => break,
        }
    }
    arms
}

/// The body a `when` selects on this host, or `None` when no arm matches.
pub(crate) fn selected_body<'a>(node: &'a Node, source: &SourceFile) -> Option<&'a Node> {
    for arm in arms(node) {
        match arm.condition {
            Some(condition) => {
                let mut diagnostics = vec![];
                if evaluate(condition, source, &mut diagnostics) == Some(true) {
                    return Some(arm.body);
                }
            }
            None => return Some(arm.body),
        }
    }
    None
}

/// The items an item-level `when` brings into the module, one branch per vector.
pub(crate) struct ExpandedItems {
    /// The selected branches, in source order.
    pub selected: Vec<Node>,
    /// Every unselected branch, kept so the checker can still check it.
    pub inactive: Vec<Vec<Node>>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Replaces each item-level `when` with the items of the branch this host selects.
///
/// Conditions in every branch are evaluated, so an unknown fact in an unselected
/// branch is still refused. Unselected branches come back separately instead of
/// leaking their declarations into the module.
pub(crate) fn expand_items(items: Vec<Node>, source: &SourceFile) -> ExpandedItems {
    let mut result = ExpandedItems {
        selected: vec![],
        inactive: vec![],
        diagnostics: vec![],
    };
    expand_into(items, source, &mut result);
    result
}

fn expand_into(items: Vec<Node>, source: &SourceFile, result: &mut ExpandedItems) {
    for node in items {
        if node.kind != K::When {
            result.selected.push(node);
            continue;
        }
        let arms = arms(&node);
        let mut chosen = None;
        for (index, arm) in arms.iter().enumerate() {
            if let Some(condition) = arm.condition {
                let value = evaluate(condition, source, &mut result.diagnostics);
                if value == Some(true) && chosen.is_none() {
                    chosen = Some(index);
                }
            }
        }
        if chosen.is_none() {
            chosen = arms.iter().position(|arm| arm.condition.is_none());
        }
        for (index, arm) in arms.into_iter().enumerate() {
            if Some(index) == chosen {
                expand_into(arm.body.children.clone(), source, result);
            } else {
                let mut branch = ExpandedItems {
                    selected: vec![],
                    inactive: vec![],
                    diagnostics: vec![],
                };
                expand_into(arm.body.children.clone(), source, &mut branch);
                result.inactive.push(branch.selected);
                result.inactive.extend(branch.inactive);
                result.diagnostics.extend(branch.diagnostics);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Integer,
}

struct Fact {
    name: &'static str,
    kind: Kind,
    values: &'static [&'static str],
}

impl Fact {
    fn hint(&self) -> String {
        match self.kind {
            Kind::Text => format!("Use one of {}.", self.quoted_values().join(", ")),
            Kind::Integer => format!("Use one of {}.", self.values.join(", ")),
        }
    }

    fn quoted_values(&self) -> Vec<String> {
        self.values.iter().map(|v| format!("\"{v}\"")).collect()
    }
}

fn fact(name: &str) -> Option<Fact> {
    Some(match name {
        "os" => Fact {
            name: "os",
            kind: Kind::Text,
            values: &OSES,
        },
        "arch" => Fact {
            name: "arch",
            kind: Kind::Text,
            values: &ARCHES,
        },
        "family" => Fact {
            name: "family",
            kind: Kind::Text,
            values: &["unix", "windows"],
        },
        "pointerWidth" => Fact {
            name: "pointerWidth",
            kind: Kind::Integer,
            values: &["32", "64"],
        },
        _ => return None,
    })
}

const OSES: [&str; 5] = ["macos", "linux", "windows", "ios", "android"];
const ARCHES: [&str; 2] = ["aarch64", "x86_64"];

/// The platform `--target` names, as its operating system and architecture.
static TARGET: std::sync::OnceLock<(&'static str, &'static str)> = std::sync::OnceLock::new();

/// Builds for `spec`, written `os` or `os-arch` (`windows-x86_64`, `ios`, `android-aarch64`),
/// instead of the host. An architecture left out is aarch64, or x86_64 for Windows.
pub fn set_target(spec: &str) -> Result<(), String> {
    let (os, arch) = spec.split_once('-').unwrap_or((spec, ""));
    let os = OSES.iter().find(|known| **known == os).ok_or_else(|| {
        format!(
            "`{os}` is not a target operating system; use one of {}.",
            OSES.join(", ")
        )
    })?;
    let arch = match arch {
        "" if *os == "windows" => "x86_64",
        "" => "aarch64",
        arch => ARCHES.iter().find(|known| **known == arch).ok_or_else(|| {
            format!(
                "`{arch}` is not a target architecture; use one of {}.",
                ARCHES.join(", ")
            )
        })?,
    };
    TARGET
        .set((os, arch))
        .map_err(|_| "--target can be given once.".to_string())
}

/// Whether `--target` names a platform other than the one the compiler runs on.
pub fn cross() -> bool {
    TARGET
        .get()
        .is_some_and(|(os, arch)| *os != std::env::consts::OS || *arch != std::env::consts::ARCH)
}

fn host_text(name: &str) -> &'static str {
    let (os, arch) = TARGET
        .get()
        .copied()
        .unwrap_or((std::env::consts::OS, std::env::consts::ARCH));
    match name {
        "os" => os,
        "arch" => arch,
        "family" => {
            if os == "windows" {
                "windows"
            } else {
                "unix"
            }
        }
        _ => "",
    }
}

fn host_pointer_width() -> i64 {
    (std::mem::size_of::<usize>() * 8) as i64
}

/// Evaluates one `when` condition. `None` means the condition is invalid, and the
/// diagnostic explaining why is already in `diagnostics`.
pub(crate) fn evaluate(
    condition: &Node,
    source: &SourceFile,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<bool> {
    match condition.kind {
        K::Group if condition.children.len() == 1 => {
            evaluate(&condition.children[0], source, diagnostics)
        }
        K::Unary => {
            let operator = source.slice(condition.children[0].span);
            if operator != "!" {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_OPERATOR",
                        format!("`{operator}` cannot combine target conditions."),
                        condition.children[0].span,
                    )
                    .with_hint("Use `!` to negate a target condition."),
                );
                return None;
            }
            evaluate(&condition.children[1], source, diagnostics).map(|value| !value)
        }
        K::Binary => {
            let operator = source.slice(condition.children[1].span);
            match operator {
                "&&" | "||" => {
                    let left = evaluate(&condition.children[0], source, diagnostics);
                    let right = evaluate(&condition.children[2], source, diagnostics);
                    match (left, right) {
                        (Some(left), Some(right)) => Some(if operator == "&&" {
                            left && right
                        } else {
                            left || right
                        }),
                        _ => None,
                    }
                }
                "==" | "!=" => compare(condition, operator, source, diagnostics),
                _ => {
                    diagnostics.push(
                        Diagnostic::new(
                            "E_TARGET_OPERATOR",
                            format!("`{operator}` cannot compare a target fact."),
                            condition.children[1].span,
                        )
                        .with_hint("Use `==` or `!=`."),
                    );
                    None
                }
            }
        }
        _ => {
            diagnostics.push(
                Diagnostic::new(
                    "E_TARGET_CONDITION",
                    "A `when` condition compares a target fact with a literal.",
                    condition.span,
                )
                .with_hint("Write, for example, `when target.os == \"macos\" { ... }`."),
            );
            None
        }
    }
}

fn compare(
    condition: &Node,
    operator: &str,
    source: &SourceFile,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<bool> {
    let left = &condition.children[0];
    let right = &condition.children[2];
    let Some((field, field_span)) = target_member(left, source) else {
        diagnostics.push(
            Diagnostic::new(
                "E_TARGET_CONDITION",
                "A `when` condition compares `target.<fact>` with a literal.",
                condition.span,
            )
            .with_hint("Write, for example, `when target.os == \"macos\" { ... }`."),
        );
        return None;
    };
    let Some(fact) = fact(field) else {
        diagnostics.push(
            Diagnostic::new(
                "E_TARGET_FACT",
                format!("`target.{field}` is not a target fact."),
                field_span,
            )
            .with_hint("Use os, arch, family or pointerWidth."),
        );
        return None;
    };
    if right.kind != K::Literal {
        diagnostics.push(
            Diagnostic::new(
                "E_TARGET_LITERAL",
                "A target comparison needs a literal on the right.",
                right.span,
            )
            .with_hint("Write the fact's value, such as \"macos\" or 64."),
        );
        return None;
    }
    let text = source.slice(right.span);
    match fact.kind {
        Kind::Text => {
            let Some(value) = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')) else {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_TYPE",
                        format!(
                            "`target.{}` compares with a string, found `{text}`.",
                            fact.name
                        ),
                        right.span,
                    )
                    .with_hint(fact.hint()),
                );
                return None;
            };
            if !fact.values.contains(&value) {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_VALUE",
                        format!(
                            "`target.{}` does not have the value \"{value}\".",
                            fact.name
                        ),
                        right.span,
                    )
                    .with_hint(fact.hint()),
                );
                return None;
            }
            let equal = value == host_text(fact.name);
            Some(if operator == "==" { equal } else { !equal })
        }
        Kind::Integer => {
            if text.starts_with('"') || matches!(text, "true" | "false") {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_TYPE",
                        format!(
                            "`target.{}` compares with an integer, found `{text}`.",
                            fact.name
                        ),
                        right.span,
                    )
                    .with_hint(fact.hint()),
                );
                return None;
            }
            let Some(value) = integer_literal(text) else {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_TYPE",
                        format!(
                            "`target.{}` compares with an integer, found `{text}`.",
                            fact.name
                        ),
                        right.span,
                    )
                    .with_hint(fact.hint()),
                );
                return None;
            };
            if !matches!(value, 32 | 64) {
                diagnostics.push(
                    Diagnostic::new(
                        "E_TARGET_VALUE",
                        format!("`target.{}` does not have the value {value}.", fact.name),
                        right.span,
                    )
                    .with_hint(fact.hint()),
                );
                return None;
            }
            let equal = value == host_pointer_width();
            Some(if operator == "==" { equal } else { !equal })
        }
    }
}

/// `target.<field>` as a member expression, with the field's span.
fn target_member<'n>(node: &'n Node, source: &'n SourceFile) -> Option<(&'n str, Span)> {
    if node.kind != K::Member || node.children.len() != 2 {
        return None;
    }
    let root = &node.children[0];
    if root.kind != K::Name || source.slice(root.span) != "target" {
        return None;
    }
    let field = &node.children[1];
    if field.kind != K::Name {
        return None;
    }
    Some((source.slice(field.span), field.span))
}

/// A decimal or hexadecimal integer literal, ignoring digit separators.
fn integer_literal(text: &str) -> Option<i64> {
    let digits = text.replace('_', "");
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).ok()
    } else if digits.chars().all(|c| c.is_ascii_digit()) && !digits.is_empty() {
        digits.parse().ok()
    } else {
        None
    }
}
