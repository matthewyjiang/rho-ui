//! Has what stands behind a condition in a view stay while the condition
//! does.
//!
//! nsh 0.11.1 compiles `{ready() && <Field … />}` to one function, so the
//! field is made anew, without its cursor, each time something `ready()`
//! reads changes. Its own tag `<If>` makes a branch only when the condition
//! turns true or false, so [`keep`] writes such conditions as one:
//!
//! - `a && b` as `<If when={a}>{b}</If>`
//! - `a ? b : c` as `<If when={!(a)} else={b}>{c}</If>`
//!
//! The parts stay in their order, and so on their lines.
//!
//! nsh makes the branch anew on purpose, for a fresh one per value, and keeps
//! it so (<https://github.com/longbridge/nsh/issues/1906>). A panel asks its
//! program again every few seconds, which would take what its user types, so
//! here a branch stays, and `<Each>` with a key makes a fresh one.

use std::{collections::HashSet, ops::Range};

use oxc::{
    allocator::Allocator,
    ast::ast::{
        ArrowFunctionExpression, BindingIdentifier, BindingPattern, CallExpression, ChainElement,
        ConditionalExpression, ExportDefaultDeclaration, ExportDefaultDeclarationKind, Expression,
        Function, FunctionBody, IfStatement, ImportDeclaration, JSXAttributeItem, JSXAttributeName,
        JSXAttributeValue, JSXChild, JSXElement, JSXElementName, JSXFragment, LogicalExpression,
        LogicalOperator, ReturnStatement, VariableDeclarator,
    },
    ast_visit::{walk, Visit},
    parser::Parser,
    span::{GetSpan as _, SourceType, Span},
    syntax::scope::ScopeFlags,
};

/// `source`, a module of TSX, with its conditions kept. As it is if it
/// doesn't parse, which nsh words for its author. Fails, in words for them, on
/// a part with React's `key`: nsh ignores it, and a form that its author thinks
/// is made anew would save what was typed for one item to the next.
pub(super) fn keep(source: &str) -> Result<String, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    if !parsed.diagnostics.is_empty() {
        return Ok(source.to_owned());
    }
    let mut names = Names::default();
    // A function may call one that is written below it.
    loop {
        let known = names.drawing.len();
        names.visit_program(&parsed.program);
        if names.drawing.len() == known {
            break;
        }
    }
    // Its tag `<If>` is its own.
    let own_if = names.own.contains("If");
    let mut conditions = Conditions {
        source,
        comments: parsed
            .program
            .comments
            .iter()
            .map(|it| range(it.span))
            .collect(),
        names,
        edits: Vec::new(),
        keyed: None,
    };
    conditions.visit_program(&parsed.program);
    if let Some(at) = conditions.keyed {
        let line = source[..at.start].lines().count();
        return Err(format!(
            "line {line}: `key` does nothing on `<{}>`. For a new part per item, put it in \
             `<Each of={{…}} key={{…}}>`.",
            &source[at]
        ));
    }
    if own_if {
        return Ok(source.to_owned());
    }
    let mut edits = conditions.edits;
    edits.sort_by_key(|(at, _)| (at.start, at.end));
    let mut kept = String::with_capacity(source.len());
    let mut done = 0;
    for (at, new) in edits {
        kept.push_str(&source[done..at.start]);
        kept.push_str(new);
        done = at.end;
    }
    kept.push_str(&source[done..]);
    Ok(kept)
}

/// Hands `each` what the function `value` gives, if it is one.
fn given<'a>(value: &Expression<'a>, mut each: impl FnMut(&Expression<'a>)) {
    match value.get_inner_expression() {
        Expression::ArrowFunctionExpression(it) => match it.get_expression() {
            Some(value) => each(value),
            None => {
                if let Some(body) = it.get_function_body() {
                    returned(body, each);
                }
            }
        },
        Expression::FunctionExpression(it) => {
            if let Some(body) = &it.body {
                returned(body, each);
            }
        }
        _ => {}
    }
}

/// Hands `each` what the `return`s of a function give.
fn returned<'a>(body: &FunctionBody<'a>, each: impl FnMut(&Expression<'a>)) {
    struct Returns<F>(F);

    impl<'a, F: FnMut(&Expression<'a>)> Visit<'a> for Returns<F> {
        fn visit_return_statement(&mut self, it: &ReturnStatement<'a>) {
            if let Some(value) = &it.argument {
                self.0(value);
            }
        }

        // Those in it return for themselves.
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    }

    Returns(each).visit_function_body(body);
}

/// What a module calls its own.
#[derive(Default)]
struct Names<'a> {
    own: HashSet<&'a str>,
    /// Its functions that give elements.
    drawing: HashSet<&'a str>,
    /// What it asks for being there, as in `props.note && …`. An `<If>` always
    /// is, whether it shows something or not.
    tested: HashSet<&'a str>,
}

impl<'a> Names<'a> {
    /// Whether what `value` comes to is, or may be, elements.
    fn draws(&self, value: &Expression<'a>) -> bool {
        match value.get_inner_expression() {
            Expression::JSXElement(_) | Expression::JSXFragment(_) => true,
            Expression::ConditionalExpression(it) => {
                self.draws(&it.consequent) || self.draws(&it.alternate)
            }
            Expression::LogicalExpression(it) => self.draws(&it.left) || self.draws(&it.right),
            Expression::CallExpression(it) => self.call_draws(it),
            Expression::ChainExpression(it) => {
                matches!(&it.expression, ChainElement::CallExpression(it) if self.call_draws(it))
            }
            Expression::StaticMemberExpression(it) => {
                it.property.name == "children" && it.object.is_specific_id("props")
            }
            _ => false,
        }
    }

    /// Whether `call` is as `part()` or as `parts.map(() => <Part />)`.
    fn call_draws(&self, call: &CallExpression<'a>) -> bool {
        match call.callee_name() {
            Some("map" | "flatMap") => {
                let each = call.arguments.first().and_then(|it| it.as_expression());
                each.is_some_and(|each| self.gives(each))
            }
            Some(name) => call.callee.is_identifier_reference() && self.drawing.contains(name),
            None => false,
        }
    }

    /// Whether `value` is a function that gives elements.
    fn gives(&self, value: &Expression<'a>) -> bool {
        let mut draws = false;
        given(value, |it| draws |= self.draws(it));
        draws
    }

    fn test(&mut self, value: &Expression<'a>) {
        match value.get_inner_expression() {
            Expression::Identifier(it) => {
                self.tested.insert(it.name.as_str());
            }
            Expression::StaticMemberExpression(it) => {
                self.tested.insert(it.property.name.as_str());
            }
            Expression::UnaryExpression(it) => self.test(&it.argument),
            Expression::BinaryExpression(it) => {
                self.test(&it.left);
                self.test(&it.right);
            }
            Expression::LogicalExpression(it) => {
                self.test(&it.left);
                self.test(&it.right);
            }
            _ => {}
        }
    }
}

impl<'a> Visit<'a> for Names<'a> {
    // Nothing in one is its own.
    fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.own.insert(it.name.as_str());
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        walk::walk_variable_declarator(self, it);
        if let (BindingPattern::BindingIdentifier(name), Some(value)) = (&it.id, &it.init) {
            if self.gives(value) {
                self.drawing.insert(name.name.as_str());
            }
        }
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        walk::walk_function(self, it, flags);
        if let (Some(name), Some(body)) = (&it.id, &it.body) {
            let mut draws = false;
            returned(body, |it| draws |= self.draws(it));
            if draws {
                self.drawing.insert(name.name.as_str());
            }
        }
    }

    fn visit_logical_expression(&mut self, it: &LogicalExpression<'a>) {
        self.test(&it.left);
        walk::walk_logical_expression(self, it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        self.test(&it.test);
        walk::walk_conditional_expression(self, it);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        self.test(&it.test);
        walk::walk_if_statement(self, it);
    }
}

/// Finds the conditions that draw something: between tags, in a prop, and as
/// what a component gives. What another function gives may be asked for being
/// there, so that stays.
struct Conditions<'s, 'a> {
    source: &'s str,
    comments: Vec<Range<usize>>,
    names: Names<'a>,
    /// What to write in place of what.
    edits: Vec<(Range<usize>, &'static str)>,
    /// The first tag that has a `key` it can't use.
    keyed: Option<Range<usize>>,
}

impl<'a> Conditions<'_, 'a> {
    fn keep(&mut self, value: &Expression<'a>) {
        let value = value.get_inner_expression();
        let whole = range(value.span());
        let (start, end) = (whole.start..whole.start, whole.end..whole.end);
        match value {
            Expression::LogicalExpression(it)
                if it.operator == LogicalOperator::And && self.names.draws(&it.right) =>
            {
                let and = self.between(it.left.span(), "&&", it.right.span());
                self.edits
                    .extend([(start, "<If when={"), (and, "}>{"), (end, "}</If>")]);
                self.keep(&it.right);
            }
            Expression::ConditionalExpression(it) if self.names.draws(value) => {
                let then = self.between(it.test.span(), "?", it.consequent.span());
                let or = self.between(it.consequent.span(), ":", it.alternate.span());
                self.edits.extend([
                    (start, "<If when={!("),
                    (then, ")} else={"),
                    (or, "}>{"),
                    (end, "}</If>"),
                ]);
                self.keep(&it.consequent);
                self.keep(&it.alternate);
            }
            _ => {}
        }
    }

    /// Where `sign` is between `one` and `other`, but for comments.
    fn between(&self, one: Span, sign: &str, other: Span) -> Range<usize> {
        let from = range(one).end;
        let gap = &self.source[from..range(other).start];
        let mut signs = gap.match_indices(sign).map(|(at, _)| from + at);
        let at = signs
            .find(|at| !self.comments.iter().any(|comment| comment.contains(at)))
            .expect("its operator stands between its parts");
        at..at + sign.len()
    }

    /// Between tags: a value, or a `List`'s function.
    fn keep_child(&mut self, child: &JSXChild<'a>) {
        if let JSXChild::ExpressionContainer(it) = child {
            if let Some(value) = it.expression.as_expression() {
                self.keep(value);
                given(value, |it| self.keep(it));
            }
        }
    }
}

/// Where `span` is in the source, as Rust counts.
fn range(span: Span) -> Range<usize> {
    let at = |offset| usize::try_from(offset).expect("a source is shorter than memory");
    at(span.start)..at(span.end)
}

fn is_component(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

fn named_component(function: &Function<'_>) -> bool {
    let name = function.id.as_ref();
    name.is_some_and(|name| is_component(name.name.as_str()))
}

impl<'a> Visit<'a> for Conditions<'_, 'a> {
    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        let own = matches!(&it.opening_element.name, JSXElementName::IdentifierReference(name)
            if self.names.own.contains(name.name.as_str()));
        for attribute in &it.opening_element.attributes {
            let JSXAttributeItem::Attribute(attribute) = attribute else {
                continue;
            };
            let JSXAttributeName::Identifier(name) = &attribute.name else {
                continue;
            };
            let tag = range(it.opening_element.name.span());
            let called = self.source[tag.clone()].rsplit('.').next();
            if name.name == "key" && called != Some("Each") {
                self.keyed.get_or_insert(tag);
            }
            if own && self.names.tested.contains(name.name.as_str()) {
                continue;
            }
            if let Some(JSXAttributeValue::ExpressionContainer(value)) = &attribute.value {
                if let Some(value) = value.expression.as_expression() {
                    self.keep(value);
                }
            }
        }
        let blank = |child: &&JSXChild<'a>| match child {
            JSXChild::Text(it) => it.value.trim().is_empty(),
            JSXChild::ExpressionContainer(it) => !it.expression.is_expression(),
            _ => false,
        };
        let lone = it.children.iter().filter(|child| !blank(child)).count() == 1;
        if !(own && lone && self.names.tested.contains("children")) {
            for child in &it.children {
                self.keep_child(child);
            }
        }
        walk::walk_jsx_element(self, it);
    }

    fn visit_jsx_fragment(&mut self, it: &JSXFragment<'a>) {
        for child in &it.children {
            self.keep_child(child);
        }
        walk::walk_jsx_fragment(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(name), Some(value)) = (&it.id, &it.init) {
            if is_component(name.name.as_str()) {
                given(value, |it| self.keep(it));
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let Some(body) = it
            .body
            .as_ref()
            .filter(|_| it.is_declaration() && named_component(it))
        {
            returned(body, |it| self.keep(it));
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
        match &it.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(it) => {
                if let Some(body) = it.body.as_ref().filter(|_| !named_component(it)) {
                    returned(body, |it| self.keep(it));
                }
            }
            declaration => {
                if let Some(value) = declaration.as_expression() {
                    given(value, |it| self.keep(it));
                }
            }
        }
        walk::walk_export_default_declaration(self, it);
    }
}
