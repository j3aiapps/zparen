//! Where a name is bound locally: by a lambda list, LET, FLET, DO, LOOP and
//! the like. It is read from the text, since code being written is often not loaded.
//! It is the web UI's `src/lisp/scope.ts`.

use crate::lisp::Dialect;
use crate::tree::{Node, NodeKind, Text, forms, parse, path_at};
use std::rc::Rc;

/// An atom's name, in lower case.
fn name(text: &Text, node: Option<&Rc<Node>>) -> Option<String> {
    let atom = node.filter(|n| n.kind == NodeKind::Atom)?;
    Some(text.slice(atom.start, atom.to).to_lowercase())
}

/// Where in a form a binding is visible.
enum Visible {
    After(usize),
    /// After the binding, and only in this range.
    Within(usize, std::ops::Range<usize>),
    /// After the bindings, and in each step form of a DO.
    AfterOrIn(usize, Vec<std::ops::RangeInclusive<usize>>),
}

impl Visible {
    fn at(&self, position: usize) -> bool {
        match self {
            Visible::After(end) => position > *end,
            Visible::Within(end, inside) => {
                position > *end && inside.start < position && position < inside.end
            }
            Visible::AfterOrIn(end, steps) => {
                position > *end || steps.iter().any(|s| s.contains(&position))
            }
        }
    }
}

/// Why a name means something outside its binding too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    /// A plain `&key` variable is also the keyword that callers pass.
    Keyword,
    /// A plain name in WITH-SLOTS is also the slot's.
    Slot,
}

struct Binder {
    node: Rc<Node>,
    visible: Visible,
    fixed: Option<Fixed>,
    /// A local function or macro, which Lisp keeps apart from variables.
    function: bool,
}

impl Binder {
    fn new(node: Rc<Node>, visible: Visible) -> Self {
        Self {
            node,
            visible,
            fixed: None,
            function: false,
        }
    }
}

/// A variable of a lambda list.
type Variable = (Rc<Node>, Option<Fixed>);

fn list(node: Option<&Rc<Node>>) -> Option<&Rc<Node>> {
    node.filter(|n| n.kind == NodeKind::List)
}

fn atom(node: Option<&Rc<Node>>) -> Option<&Rc<Node>> {
    node.filter(|n| n.kind == NodeKind::Atom)
}

/// The variables a lambda list binds: required, &optional, &key, &rest, &aux and destructured ones.
fn variables(text: &Text, of: Option<&Rc<Node>>, specialized: bool) -> Vec<Variable> {
    let Some(of) = of else { return Vec::new() };
    match of.kind {
        NodeKind::Atom => return vec![(of.clone(), None)],
        NodeKind::List => {}
        _ => return Vec::new(),
    }
    let mut out = Vec::new();
    let mut section = String::from("required");
    for part in forms(&of.children) {
        if let Some(keyword) = name(text, Some(part)).filter(|n| n.starts_with('&')) {
            section = keyword;
            continue;
        }
        let fixed = (section == "&key").then_some(Fixed::Keyword);
        if part.kind == NodeKind::Atom {
            out.push((part.clone(), fixed));
        } else if part.kind == NodeKind::List {
            let inner = forms(&part.children);
            let first = inner.first().copied();
            if section == "required" && !specialized {
                out.extend(variables(text, Some(part), false));
            } else if section == "&key" && list(first).is_some() {
                // ((:keyword variable) default) binds the variable.
                let named = forms(&first.unwrap().children).get(1).copied();
                out.extend(named.map(|n| (n.clone(), None)));
            } else {
                out.extend(first.map(|n| (n.clone(), fixed)));
            }
            // (name default supplied-p) binds supplied-p too.
            if section == "&optional" || section == "&key" {
                out.extend(atom(inner.get(2).copied()).map(|n| (n.clone(), None)));
            }
        }
    }
    out
}

fn binders(text: &Text, form: &Rc<Node>) -> Vec<Binder> {
    let parts = forms(&form.children);
    let part = |i: usize| parts.get(i).copied();
    let Some(kind) = name(text, part(0)) else {
        return Vec::new();
    };
    let kind = kind
        .strip_prefix("cl:")
        .or(kind.strip_prefix("common-lisp:"))
        .unwrap_or(&kind);
    let bind = |(node, fixed): Variable, visible: Visible| Binder {
        fixed,
        ..Binder::new(node, visible)
    };
    let after_each = |nodes: Vec<Variable>| -> Vec<Binder> {
        let after = |v: Variable| {
            let end = v.0.to;
            bind(v, Visible::After(end))
        };
        nodes.into_iter().map(after).collect()
    };
    match kind {
        "defun" | "defmacro" | "defgeneric" | "define-compiler-macro" => {
            after_each(variables(text, part(2), false))
        }
        "lambda" => after_each(variables(text, part(1), false)),
        // The lambda list comes after any qualifiers.
        "defmethod" => {
            let lambda_list = parts.iter().skip(2).find(|p| p.kind == NodeKind::List);
            after_each(variables(text, lambda_list.copied(), true))
        }
        "let" | "let*" | "symbol-macrolet" | "prog" | "prog*" => {
            let Some(bindings) = list(part(1)) else {
                return Vec::new();
            };
            forms(&bindings.children)
                .into_iter()
                .filter_map(|b| {
                    let node = match b.kind {
                        NodeKind::Atom => b.clone(),
                        NodeKind::List => (*forms(&b.children).first()?).clone(),
                        _ => return None,
                    };
                    // LET reads its values before any of its variables exist. LET* sees the earlier ones.
                    let end = if kind.ends_with('*') {
                        b.to
                    } else {
                        bindings.to
                    };
                    Some(Binder::new(node, Visible::After(end)))
                })
                .collect()
        }
        "flet" | "labels" | "macrolet" => {
            let Some(definitions) = list(part(1)) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for d in forms(&definitions.children) {
                if d.kind != NodeKind::List {
                    continue;
                }
                let inner = forms(&d.children);
                let own = variables(text, inner.get(1).copied(), false);
                out.extend(own.into_iter().map(|v| {
                    let visible = Visible::Within(v.0.to, d.start..d.to);
                    bind(v, visible)
                }));
                // LABELS functions can call each other. FLET's and MACROLET's are visible in the body.
                let from = if kind == "labels" {
                    definitions.start
                } else {
                    definitions.to
                };
                out.extend(atom(inner.first().copied()).map(|node| Binder {
                    function: true,
                    ..Binder::new(node.clone(), Visible::After(from))
                }));
            }
            out
        }
        "destructuring-bind" | "multiple-value-bind" => {
            let Some(end) = part(2).or(part(1)).map(|n| n.to) else {
                return Vec::new();
            };
            variables(text, part(1), false)
                .into_iter()
                .map(|v| bind(v, Visible::After(end)))
                .collect()
        }
        "dolist" | "dotimes" | "do-symbols" | "do-external-symbols" => {
            let Some(spec) = list(part(1)) else {
                return Vec::new();
            };
            let inner = forms(&spec.children);
            let end = inner.get(1).or(inner.first()).map_or(spec.to, |n| n.to);
            atom(inner.first().copied())
                .map(|node| Binder::new(node.clone(), Visible::After(end)))
                .into_iter()
                .collect()
        }
        "with-slots" | "with-accessors" => {
            let Some(spec) = list(part(1)) else {
                return Vec::new();
            };
            let end = part(2).unwrap_or(spec).to;
            forms(&spec.children)
                .into_iter()
                .filter_map(|s| match s.kind {
                    NodeKind::Atom if kind == "with-slots" => Some((s.clone(), Some(Fixed::Slot))),
                    NodeKind::List => {
                        Some((atom(forms(&s.children).first().copied())?.clone(), None))
                    }
                    _ => None,
                })
                .map(|v| bind(v, Visible::After(end)))
                .collect()
        }
        "do" | "do*" => {
            let Some(bindings) = list(part(1)) else {
                return Vec::new();
            };
            let specs = forms(&bindings.children);
            // Step forms see every variable. DO's first values see none, and DO*'s the earlier ones.
            let steps = || {
                specs
                    .iter()
                    .filter_map(|v| Some(list(Some(v))?.clone()))
                    .filter_map(|v| Some(forms(&v.children).get(2)?.from..=v.to))
                    .collect()
            };
            specs
                .iter()
                .filter_map(|v| {
                    let node = match v.kind {
                        NodeKind::List => atom(forms(&v.children).first().copied())?.clone(),
                        _ => atom(Some(v))?.clone(),
                    };
                    let end = if kind == "do*" { v.to } else { bindings.to };
                    Some(Binder::new(node, Visible::AfterOrIn(end, steps())))
                })
                .collect()
        }
        // FOR, AS and WITH name a variable, or a list of them to destructure.
        "loop" => parts
            .windows(2)
            .skip(1)
            .filter(|w| {
                name(text, Some(w[0])).is_some_and(|n| {
                    matches!(n.strip_prefix(':').unwrap_or(&n), "for" | "as" | "with")
                })
            })
            .flat_map(|w| after_each(variables(text, Some(w[1]), false)))
            .collect(),
        // WITH-OPEN-FILE and other WITH- macros bind the first name of their first argument.
        _ if kind.starts_with("with-") => {
            let Some(spec) = list(part(1)) else {
                return Vec::new();
            };
            atom(forms(&spec.children).first().copied())
                .map(|node| Binder::new(node.clone(), Visible::After(spec.to)))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// A local binding: the name that makes it, and the form it is made in.
pub struct Binding {
    pub node: Rc<Node>,
    pub owner: Rc<Node>,
    pub fixed: Option<Fixed>,
    pub function: bool,
}

/// An atom's name as Lisp usually reads it.
pub fn symbol_name(text: &Text, node: &Rc<Node>) -> Option<String> {
    name(text, Some(node))
}

/// The local binding of the name at the end of `path`. The innermost binding wins.
pub fn binding_of(text: &Text, path: &[&Rc<Node>]) -> Option<Binding> {
    let (at, around) = path.split_last()?;
    let wanted = name(text, Some(at)).filter(|n| !n.starts_with([':', '&']))?;
    around.iter().rev().find_map(|form| {
        let mut found = binders(text, form);
        let own = found.iter().position(|b| Rc::ptr_eq(&b.node, at));
        let ix = own.or_else(|| {
            found.iter().position(|b| {
                name(text, Some(&b.node)).as_ref() == Some(&wanted) && b.visible.at(at.start)
            })
        })?;
        let binder = found.swap_remove(ix);
        Some(Binding {
            node: binder.node,
            owner: (*form).clone(),
            fixed: binder.fixed,
            function: binder.function,
        })
    })
}

/// Where the name at `position` is bound locally.
pub fn local_binding(dialect: Dialect, text: &Text, position: usize) -> Option<usize> {
    let roots = parse(dialect, &text.chars);
    Some(binding_of(text, &path_at(&roots, position))?.node.start)
}

/// Whether a form in `node` binds `wanted` as a function, or as a variable.
pub fn binds(text: &Text, node: &Rc<Node>, wanted: &str, function: bool) -> bool {
    node.kind == NodeKind::List
        && (binders(text, node).iter().any(|b| {
            b.function == function && name(text, Some(&b.node)).as_deref() == Some(wanted)
        }) || node
            .children
            .iter()
            .any(|child| binds(text, child, wanted, function)))
}

/// The local names in scope at `position`, innermost first. The name being typed there is not one of them.
pub fn locals_at(dialect: Dialect, text: &Text, position: usize) -> Vec<String> {
    let roots = parse(dialect, &text.chars);
    let mut out: Vec<String> = Vec::new();
    for form in path_at(&roots, position).into_iter().rev() {
        for b in binders(text, form) {
            let typed = b.node.from <= position && position <= b.node.to;
            if let Some(name) = name(text, Some(&b.node))
                && !typed
                && b.visible.at(position)
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` marks the use with `|` and its binding with `^`. No `^` means the name is free.
    fn check(text: &str) {
        let plain = text.replace(['|', '^'], "");
        let want = text.find('^').map(|i| i - text[..i].matches('|').count());
        let used = text.find('|').unwrap();
        let used = used - text[..used].matches('^').count();
        assert_eq!(
            local_binding(Dialect::CommonLisp, &Text::new(&plain), used),
            want,
            "{text}"
        );
    }

    #[test]
    fn finds_parameters_and_let_variables() {
        check("(defun f (^x) (+ |x 1))");
        check("(defun f (a &key (^b 1 c)) |b)");
        check("(defun f (a &key (b 1 ^c)) |c)");
        check("(defun f (&key ((:b ^v) 1)) |v)");
        check("(defmethod f :after ((^p point) y) |p)");
        check("(defmethod f ((p point) y) |point)");
        check("(lambda (^x) |x)");
        check("(let ((^a 1)) (let ((b 2)) |a))");
        check("(let ((a 1)) (let ((^a 2)) |a))");
        check("(defun f (^a) (let ((a |a)) a))");
        check("(let* ((^a 1) (b |a)) b)");
        check("(cl:let ((^a 1)) |a)");
    }

    #[test]
    fn finds_local_functions_loops_and_destructuring() {
        check("(flet ((^g (x) x)) (|g 1))");
        check("(flet ((g (^x) |x)) (g 1))");
        check("(flet ((g (x) (|g x))) 1)");
        check("(labels ((^g (x) (|g x))) 1)");
        check("(destructuring-bind (a (^b c)) (f) |b)");
        check("(multiple-value-bind (^q r) (floor 1 2) |q)");
        check("(dolist (^x xs) (print |x))");
        check("(dolist (x |x) (print x))");
        check("(do ((^i 0 (1+ |i))) ((> i 3)) i)");
        check("(do ((i |i (1+ i))) ((> i 3)) i)");
        check("(loop for ^x in xs collect |x)");
        check("(with-open-file (^s path) (read |s))");
        check("(with-slots (^a) p |a)");
    }

    #[test]
    fn leaves_free_names_and_keywords_alone() {
        check("(defun f (x) (|g x))");
        check("(let ((a 1)) |:a)");
        check("|x");
        check("(defun f () \"|x\")");
    }

    #[test]
    fn lists_the_names_in_scope_innermost_first() {
        let text = "(defun f (circle) (let ((r 1) (n 2)) (g r )))";
        let at = text.find(" )))").unwrap() + 1;
        let locals = locals_at(Dialect::CommonLisp, &Text::new(text), at);
        assert_eq!(locals, ["r", "n", "circle"]);
        let typing = text.find("n 2").unwrap() + 1;
        let locals = locals_at(Dialect::CommonLisp, &Text::new(text), typing);
        assert_eq!(locals, ["circle"]);
    }
}
