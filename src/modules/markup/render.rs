use colored::{Color, ColoredString, Colorize};
use rand::Rng;

use crate::markup::{DiceExpr, Node, parse};

// Each `[...]` is rolled with the given `rng`.
pub fn render(input: &str, rng: &mut impl Rng) -> String {
    render_nodes(&parse(input), rng)
}

pub fn render_nodes(nodes: &[Node], rng: &mut impl Rng) -> String {
    let mut out = String::new();
    write_nodes(
        nodes,
        Style::default(),
        &mut |expr| expr.eval(rng).to_string(),
        &mut out,
    );
    out
}

// Like `render`, for the program's own text, which has nothing to roll: a
// `[...]` in it is written out as it stands.
pub(crate) fn render_unrolled(input: &str) -> String {
    render_nodes_unrolled(&parse(input))
}

// Like `render_nodes`, but each `[...]` is written out rather than rolled:
// for text shown as a record of what came up, where a fresh roll would print
// a number the table never saw.
pub(crate) fn render_nodes_unrolled(nodes: &[Node]) -> String {
    let mut out = String::new();
    write_nodes(nodes, Style::default(), &mut DiceExpr::to_string, &mut out);
    out
}

#[derive(Debug, Clone, Copy, Default)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
    color: Option<Color>,
}

impl Style {
    fn apply(self, text: &str) -> ColoredString {
        let mut styled = text.normal();
        if self.bold {
            styled = styled.bold();
        }
        if self.italic {
            styled = styled.italic();
        }
        if self.underline {
            styled = styled.underline();
        }
        if let Some(color) = self.color {
            styled = styled.color(color);
        }
        styled
    }
}

// `dice` turns each `[...]` into its text: rolled, or written out.
fn write_nodes(
    nodes: &[Node],
    style: Style,
    dice: &mut impl FnMut(&DiceExpr) -> String,
    out: &mut String,
) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(&style.apply(text).to_string()),
            Node::Dice(expr) => out.push_str(&style.apply(&dice(expr)).to_string()),
            Node::Bold(children) => write_nodes(
                children,
                Style {
                    bold: true,
                    ..style
                },
                dice,
                out,
            ),
            Node::Italic(children) => write_nodes(
                children,
                Style {
                    italic: true,
                    ..style
                },
                dice,
                out,
            ),
            Node::Underline(children) => write_nodes(
                children,
                Style {
                    underline: true,
                    ..style
                },
                dice,
                out,
            ),
            Node::Color { color, children } => write_nodes(
                children,
                Style {
                    color: Some(*color),
                    ..style
                },
                dice,
                out,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;

    use super::*;
    use crate::modules::generator::Generator;

    // Tests assert against ANSI output, so colouring must not be turned off
    // by the environment `cargo test` happens to run in.
    fn render_colored(input: &str) -> String {
        colored::control::set_override(true);
        render(input, &mut Generator::seed_from_u64(0))
    }

    #[test]
    fn dice_can_be_written_out_instead_of_rolled() {
        colored::control::set_override(true);

        let rendered = render_nodes_unrolled(&parse("gain *[1d10] Bends*"));

        assert_eq!(
            rendered,
            format!("gain {}{}", "1d10".italic(), " Bends".italic())
        );
    }

    #[test]
    fn plain_text_is_left_alone() {
        assert_eq!(render_colored("just text"), "just text");
    }

    #[test]
    fn single_styles() {
        assert_eq!(render_colored("**b**"), "b".bold().to_string());
        assert_eq!(render_colored("__u__"), "u".underline().to_string());
        assert_eq!(render_colored("{red|r}"), "r".red().to_string());
    }

    #[test]
    fn nested_styles_reach_every_leaf() {
        assert_eq!(
            render_colored("{red|plain **bold**}"),
            format!("{}{}", "plain ".red(), "bold".red().bold())
        );
    }

    #[test]
    fn nesting_order_does_not_matter() {
        assert_eq!(
            render_colored("**__{red|x}__**"),
            render_colored("{red|**__x__**}")
        );
    }

    #[test]
    fn dice_inherit_surrounding_styles() {
        // A d1 always rolls 1, so 3d1 is deterministically 3.
        assert_eq!(
            render_colored("{red|**[3d1]**}"),
            "3".red().bold().to_string()
        );
    }

    #[test]
    fn malformed_markup_renders_as_text() {
        assert_eq!(
            render_colored("**unclosed, {nope|x}, [see pg. 12]"),
            "**unclosed, {nope|x}, [see pg. 12]"
        );
    }

    #[test]
    fn hex_colour() {
        assert_eq!(
            render_colored("{#ff8800|x}"),
            "x".truecolor(255, 136, 0).to_string()
        );
    }
}
