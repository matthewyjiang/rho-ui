//! A command takes its row's size. Icon buttons and links can be smaller;
//! other text that belongs to a line or chip opts into `design::INLINE`.

use std::{fs, path::Path};

use anyhow::{ensure, Context as _, Result};
use syn::{visit::Visit, Expr, ExprCall, ExprMethodCall};

pub(crate) fn check(root: &Path) -> Result<()> {
    let mut files = Vec::new();
    crate::rust_files(&root.join("crates/rho-ui/src"), &mut files)?;
    ensure!(!files.is_empty(), "no app source files found");
    let mut count = 0;
    for file in files {
        let source = fs::read_to_string(&file)?;
        let parsed = syn::parse_file(&source).with_context(|| file.display().to_string())?;
        let mut buttons = Buttons::default();
        buttons.visit_file(&parsed);
        for line in buttons.lines {
            println!("{}:{line}: extra-small text button: use the row's size (usually TOOL), or INLINE for metadata", file.display());
            count += 1;
        }
    }
    ensure!(count == 0, "{count} extra-small text buttons");
    Ok(())
}

#[derive(Default)]
struct Buttons {
    lines: Vec<usize>,
}

fn extra_small(expr: &Expr) -> bool {
    matches!(expr, Expr::Path(path) if path.path.segments.last().is_some_and(|s| s.ident == "XSmall"))
}

// A builder can get its label later, as Clone to… and Cloning… do.
fn button_builder(expr: &Expr) -> bool {
    let call = match expr {
        Expr::Path(path) => return path.path.is_ident("button"),
        Expr::Call(call) => call,
        _ => return false,
    };
    let Expr::Path(function) = call.func.as_ref() else {
        return false;
    };
    let mut parts = function.path.segments.iter().rev();
    let Some(method) = parts.next() else {
        return false;
    };
    method.ident.to_string().ends_with("_button")
        || (method.ident == "new" && parts.next().is_some_and(|s| s.ident == "Button"))
}

impl<'ast> Visit<'ast> for Buttons {
    // Visit a whole builder chain together. Arguments (including icon
    // builders) are separate chains, not sizes of the enclosing button.
    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        let mut call = node;
        let mut xs = None;
        let mut label = false;
        let mut icon = false;
        let mut link = false;
        let root = loop {
            let method = &call.method;
            if method == "xsmall" || (method == "with_size" && call.args.iter().any(extra_small)) {
                xs = Some(method.span().start().line);
            }
            label |= method == "label";
            icon |= method == "icon";
            link |= method == "link" || method == "text";
            for arg in &call.args {
                self.visit_expr(arg);
            }
            match call.receiver.as_ref() {
                Expr::MethodCall(next) => call = next,
                receiver => break receiver,
            }
        };
        self.visit_expr(root);
        let command = label || (!icon && button_builder(root));
        if let Some(line) = xs.filter(|_| command && !link) {
            self.lines.push(line);
        }
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if let Expr::Path(path) = node.func.as_ref() {
            let install = path
                .path
                .segments
                .last()
                .filter(|s| s.ident == "render_install");
            if let Some(name) = install.filter(|_| node.args.iter().any(extra_small)) {
                self.lines.push(name.ident.span().start().line);
            }
        }
        syn::visit::visit_expr_call(self, node);
    }
}

#[test]
fn the_check_catches_stretched_buttons_but_not_nested_icons() {
    let source = r"
        fn row() {
            button.secondary().xsmall().h_6().px_2();
            Button::new(id).with_size(Size::XSmall).label(name);
            Button::new(id).icon(Icon::new(mark).xsmall()).label(name);
            Button::new(id).xsmall().icon(mark);
            Icon::new(mark).xsmall().h_6();
            Button::new(id).with_size(INLINE).label(name);
        }
    ";
    let mut buttons = Buttons::default();
    buttons.visit_file(&syn::parse_file(source).expect("a row"));
    assert_eq!(buttons.lines, [3, 4]);
}
