//! Has a view import only `rho-ui`. nsh's own modules hold parts that Rho UI
//! has tamed first, such as a text view whose colors for code can freeze the
//! app, and a file beside the view isn't there for it.

use oxc::{
    allocator::Allocator,
    ast::ast::{
        ExportAllDeclaration, ExportFromDeclaration, Expression, ImportDeclaration,
        ImportExpression, TSExternalModuleReference,
    },
    ast_visit::{walk, Visit},
    parser::Parser,
    span::{GetSpan as _, SourceType, Span},
};

/// Fails, in words for its author, if the view `source` imports anything else.
/// One that doesn't parse passes: nsh words that.
pub(super) fn check(source: &str) -> Result<(), String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    let mut imports = Imports {
        source,
        other: None,
    };
    if parsed.diagnostics.is_empty() {
        imports.visit_program(&parsed.program);
    }
    let Some(at) = imports.other else {
        return Ok(());
    };
    let start = usize::try_from(at.start).expect("a source is shorter than memory");
    let line = source[..start].matches('\n').count() + 1;
    let named = at.source_text(source);
    Err(format!(
        "Line {line} of view.tsx imports {named}. A panel's view can only import from \"rho-ui\"."
    ))
}

struct Imports<'s> {
    source: &'s str,
    /// The first that isn't `rho-ui`: its name as written.
    other: Option<Span>,
}

impl Imports<'_> {
    fn import(&mut self, at: Span) {
        let name = at.source_text(self.source);
        if !matches!(name, "\"rho-ui\"" | "'rho-ui'") {
            self.other.get_or_insert(at);
        }
    }
}

impl<'a> Visit<'a> for Imports<'_> {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.import(it.source.span);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.import(it.source.span);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.import(it.source.span);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        let source: &Expression<'a> = &it.source;
        self.import(source.span());
        walk::walk_import_expression(self, it);
    }

    fn visit_ts_external_module_reference(&mut self, it: &TSExternalModuleReference<'a>) {
        self.import(it.expression.span);
    }
}
