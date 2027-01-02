//! Has a view import only `rho-ui`. nsh's own modules hold parts that Rho UI
//! has tamed first, such as a text view whose colors for code can freeze the
//! app, and a file beside the view isn't there for it.

use oxc::{
    allocator::Allocator,
    ast::ast::{
        ExportAllDeclaration, ExportFromDeclaration, Expression, ImportDeclaration,
        ImportExpression, StringLiteral, TSExternalModuleReference,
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
    let mut imports = Imports { other: None };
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

struct Imports {
    /// Where the first that isn't `rho-ui` is named.
    other: Option<Span>,
}

impl Imports {
    fn import(&mut self, name: &StringLiteral<'_>) {
        if name.value.as_str() != "rho-ui" {
            self.other.get_or_insert(name.span);
        }
    }
}

impl<'a> Visit<'a> for Imports {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.import(&it.source);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        self.import(&it.source);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.import(&it.source);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        match &it.source {
            Expression::StringLiteral(name) => self.import(name),
            // Worked out as the view runs.
            other => {
                self.other.get_or_insert(other.span());
            }
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_ts_external_module_reference(&mut self, it: &TSExternalModuleReference<'a>) {
        self.import(&it.expression);
    }
}
