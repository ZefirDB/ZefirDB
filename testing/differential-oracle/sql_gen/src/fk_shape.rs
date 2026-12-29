//! The foreign key situations that the fuzzer must reach.
//!
//! One list drives three things: the generator builds a shape that the
//! schema lacks, the runner reports which shapes its statements touched, and
//! CI fails a run that never reached a shape that applies. A new variant
//! fails the build at every `match` until all three handle it.

use strum::IntoEnumIterator;

use crate::schema::{FkAction, ForeignKey, Schema, Table};

/// A foreign key situation in a schema. `FkShape::iter()` lists every
/// shape, in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, strum::EnumIter)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum FkShape {
    /// A foreign key with more than one column.
    CompositeKey,
    /// A foreign key that references the PRIMARY KEY of a parent whose
    /// primary key has more than one column.
    CompositePrimaryKeyParent,
    /// A grandchild, a child and a parent, three tables, where the keys of
    /// both levels CASCADE on delete, so that one delete cascades twice.
    CascadeChain,
    /// One parent with a RESTRICT child and a CASCADE child: two foreign
    /// keys, in one child table or in two. The order in which the engine
    /// applies them decides the result.
    RestrictCascadeSiblings,
    /// A table with a foreign key that references the table itself.
    SelfReference,
    /// Two tables whose foreign keys reference each other.
    MutualReference,
    /// A foreign key with ON DELETE SET DEFAULT or ON UPDATE SET DEFAULT.
    SetDefaultChild,
    /// A child column whose type differs from its parent column's type, such as
    /// TEXT referencing INTEGER. The parent's affinity converts the child value
    /// before the comparison.
    CrossType,
    /// A DEFERRABLE INITIALLY DEFERRED foreign key.
    DeferredChild,
    /// A trigger on the parent or the child of a foreign key, such as one
    /// that deletes the children of a parent row before the parent's
    /// delete, or inserts the parent of a new child row. Its writes run
    /// inside the statement that fires it, before that statement's foreign
    /// key checks.
    TriggerOnKeyTable,
}

/// The statement that builds a missing shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShapeBuilder {
    CreateTable,
    CreateTrigger,
}

impl FkShape {
    /// The statement that builds the shape when the schema lacks it.
    pub(crate) fn builder(self) -> ShapeBuilder {
        match self {
            FkShape::CompositeKey
            | FkShape::CompositePrimaryKeyParent
            | FkShape::CascadeChain
            | FkShape::RestrictCascadeSiblings
            | FkShape::SelfReference
            | FkShape::MutualReference
            | FkShape::SetDefaultChild
            | FkShape::CrossType
            | FkShape::DeferredChild => ShapeBuilder::CreateTable,
            FkShape::TriggerOnKeyTable => ShapeBuilder::CreateTrigger,
        }
    }
    /// Every shape, in declaration order.
    pub fn all() -> Vec<FkShape> {
        FkShape::iter().collect()
    }

    /// Whether `schema` has the shape.
    pub fn is_present(self, schema: &Schema) -> bool {
        !self.tables(schema).is_empty()
    }

    /// The tables of `schema` that take part in the shape, each once: the
    /// child and parent tables of the foreign keys that make it up. Empty
    /// when the schema lacks the shape. A foreign key whose parent table does
    /// not exist takes part in no shape.
    pub fn tables<'a>(self, schema: &'a Schema) -> Vec<&'a Table> {
        let links = links(schema);
        let mut tables: Vec<&Table> = Vec::new();
        let mut add = |table: &'a Table| {
            if !tables.iter().any(|t| std::ptr::eq(*t, table)) {
                tables.push(table);
            }
        };
        match self {
            FkShape::CompositeKey => {
                for link in links.iter().filter(|l| l.fk.columns.len() > 1) {
                    link.add_to(&mut add);
                }
            }
            FkShape::CompositePrimaryKeyParent => {
                for link in links.iter().filter(|l| references_composite_primary_key(l)) {
                    link.add_to(&mut add);
                }
            }
            FkShape::CascadeChain => {
                for upper in links.iter().filter(|l| cascades_to_other_table(l)) {
                    for lower in links.iter().filter(|l| {
                        cascades_to_other_table(l)
                            && std::ptr::eq(l.parent, upper.child)
                            && !std::ptr::eq(l.child, upper.parent)
                    }) {
                        add(lower.child);
                        upper.add_to(&mut add);
                    }
                }
            }
            FkShape::RestrictCascadeSiblings => {
                for parent in &schema.tables {
                    let children = |action: FkAction| -> Vec<&Link<'a>> {
                        links
                            .iter()
                            .filter(|l| std::ptr::eq(l.parent, parent) && l.fk.on_delete == action)
                            .collect()
                    };
                    let (restrict, cascade) =
                        (children(FkAction::Restrict), children(FkAction::Cascade));
                    if !restrict.is_empty() && !cascade.is_empty() {
                        for link in restrict.into_iter().chain(cascade) {
                            link.add_to(&mut add);
                        }
                    }
                }
            }
            FkShape::SelfReference => {
                for link in links.iter().filter(|l| std::ptr::eq(l.child, l.parent)) {
                    add(link.child);
                }
            }
            FkShape::MutualReference => {
                for link in links.iter().filter(|l| !std::ptr::eq(l.child, l.parent)) {
                    let back = links.iter().any(|other| {
                        std::ptr::eq(other.child, link.parent)
                            && std::ptr::eq(other.parent, link.child)
                    });
                    if back {
                        link.add_to(&mut add);
                    }
                }
            }
            FkShape::SetDefaultChild => {
                for link in links.iter().filter(|l| {
                    l.fk.on_delete == FkAction::SetDefault || l.fk.on_update == FkAction::SetDefault
                }) {
                    link.add_to(&mut add);
                }
            }
            FkShape::CrossType => {
                for link in links.iter().filter(|l| has_cross_type_column(schema, l)) {
                    link.add_to(&mut add);
                }
            }
            FkShape::DeferredChild => {
                for link in links.iter().filter(|l| l.fk.deferred) {
                    link.add_to(&mut add);
                }
            }
            FkShape::TriggerOnKeyTable => {
                for link in links
                    .iter()
                    .filter(|l| schema.has_trigger(l.child) || schema.has_trigger(l.parent))
                {
                    link.add_to(&mut add);
                }
            }
        }
        tables
    }
}

/// Every shape that `schema` lacks, in declaration order. A run must reach
/// every shape.
pub(crate) fn missing_shapes(schema: &Schema) -> Vec<FkShape> {
    FkShape::iter()
        .filter(|shape| !shape.is_present(schema))
        .collect()
}

/// A foreign key whose child and parent tables both exist.
struct Link<'a> {
    child: &'a Table,
    fk: &'a ForeignKey,
    parent: &'a Table,
}

impl<'a> Link<'a> {
    fn add_to(&self, add: &mut impl FnMut(&'a Table)) {
        add(self.child);
        add(self.parent);
    }
}

fn links(schema: &Schema) -> Vec<Link<'_>> {
    schema
        .tables
        .iter()
        .flat_map(|child| {
            child.foreign_keys.iter().filter_map(move |fk| {
                schema
                    .parent_of(fk)
                    .map(|parent| Link { child, fk, parent })
            })
        })
        .collect()
}

/// Whether the foreign key references its parent's whole primary key, and
/// that key has more than one column.
fn references_composite_primary_key(link: &Link) -> bool {
    let mut primary_key = link.parent.primary_key_columns();
    if primary_key.len() < 2 {
        return false;
    }
    if link.fk.parent_columns.is_empty() {
        return true;
    }
    let mut referenced = link.fk.parent_columns.clone();
    primary_key.sort();
    referenced.sort();
    primary_key == referenced
}

fn cascades_to_other_table(link: &Link) -> bool {
    link.fk.on_delete == FkAction::Cascade && !std::ptr::eq(link.child, link.parent)
}

/// Whether a child column of the foreign key has another type than the
/// parent column it references, in the sense of `FkShape::CrossType`.
fn has_cross_type_column(schema: &Schema, link: &Link) -> bool {
    let Some(referenced) = schema.referenced_columns(link.fk) else {
        return false;
    };
    link.fk
        .columns
        .iter()
        .zip(&referenced)
        .any(|(child, parent)| {
            let child = link.child.columns.iter().find(|c| &c.name == child);
            let parent = link.parent.columns.iter().find(|c| &c.name == parent);
            let (Some(child), Some(parent)) = (child, parent) else {
                return false;
            };
            child.data_type != parent.data_type
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ColumnDef, DataType, SchemaBuilder};

    /// A table whose first column is its INTEGER PRIMARY KEY, with the other
    /// columns of `columns`.
    fn table(name: &str, columns: &[(&str, DataType)]) -> Table {
        let mut defs = vec![ColumnDef::new("id", DataType::Integer).primary_key()];
        defs.extend(columns.iter().map(|(c, t)| ColumnDef::new(*c, *t)));
        Table::new(name, defs)
    }

    /// A NO ACTION foreign key of `columns` to `parent(parent_columns)`.
    fn fk(columns: &[&str], parent: &str, parent_columns: &[&str]) -> ForeignKey {
        ForeignKey {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            parent_database: None,
            parent_table: parent.to_string(),
            parent_columns: parent_columns.iter().map(|c| c.to_string()).collect(),
            on_delete: FkAction::NoAction,
            on_update: FkAction::NoAction,
            deferred: false,
        }
    }

    fn on_delete(action: FkAction, fk: ForeignKey) -> ForeignKey {
        ForeignKey {
            on_delete: action,
            ..fk
        }
    }

    fn schema(tables: Vec<Table>) -> Schema {
        tables
            .into_iter()
            .fold(SchemaBuilder::new(), SchemaBuilder::table)
            .build()
    }

    fn present(shape: FkShape, schema: &Schema) -> bool {
        shape.is_present(schema)
    }

    fn table_names(shape: FkShape, schema: &Schema) -> Vec<&str> {
        let mut names: Vec<&str> = shape
            .tables(schema)
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        names.sort_unstable();
        names
    }

    /// A parent `p` with a composite UNIQUE key (a, b) and a child `c`
    /// whose foreign key `child_fk` references it.
    fn parent_and_child(child_columns: &[(&str, DataType)], child_fk: ForeignKey) -> Schema {
        let parent = table("p", &[("a", DataType::Integer), ("b", DataType::Text)])
            .with_unique_key(vec!["a".to_string(), "b".to_string()]);
        let child = table("c", child_columns).with_foreign_key(child_fk);
        schema(vec![parent, child])
    }

    #[test]
    fn composite_key_needs_a_foreign_key_of_several_columns() {
        let columns = [("x", DataType::Integer), ("y", DataType::Text)];
        let composite = parent_and_child(&columns, fk(&["x", "y"], "p", &["a", "b"]));
        assert!(present(FkShape::CompositeKey, &composite));
        assert_eq!(table_names(FkShape::CompositeKey, &composite), ["c", "p"]);

        let single = parent_and_child(&columns, fk(&["x"], "p", &["id"]));
        assert!(!present(FkShape::CompositeKey, &single));
    }

    #[test]
    fn a_foreign_key_to_a_missing_parent_takes_part_in_no_shape() {
        let columns = [("x", DataType::Integer), ("y", DataType::Text)];
        let orphan = parent_and_child(&columns, fk(&["x", "y"], "gone", &["a", "b"]));
        assert!(!present(FkShape::CompositeKey, &orphan));
    }

    #[test]
    fn composite_primary_key_parent_needs_a_reference_to_the_whole_primary_key() {
        let parent = Table::new(
            "p",
            vec![
                ColumnDef::new("a", DataType::Integer).primary_key(),
                ColumnDef::new("b", DataType::Text).primary_key(),
                ColumnDef::new("u", DataType::Integer),
                ColumnDef::new("v", DataType::Integer),
            ],
        )
        .with_unique_key(vec!["u".to_string(), "v".to_string()]);
        let child = |fk: ForeignKey| {
            table("c", &[("x", DataType::Integer), ("y", DataType::Text)]).with_foreign_key(fk)
        };
        for implicit_or_explicit in [fk(&["x", "y"], "p", &[]), fk(&["x", "y"], "p", &["a", "b"])] {
            let schema = schema(vec![parent.clone(), child(implicit_or_explicit)]);
            assert!(present(FkShape::CompositePrimaryKeyParent, &schema));
        }
        let to_unique = schema(vec![parent, child(fk(&["x", "y"], "p", &["u", "v"]))]);
        assert!(!present(FkShape::CompositePrimaryKeyParent, &to_unique));
        let single_primary_key =
            parent_and_child(&[("x", DataType::Integer)], fk(&["x"], "p", &[]));
        assert!(!present(
            FkShape::CompositePrimaryKeyParent,
            &single_primary_key
        ));
    }

    #[test]
    fn cascade_chain_needs_two_cascading_levels_over_three_tables() {
        let chain = |upper: FkAction| {
            schema(vec![
                table("p", &[]),
                table("c", &[("pid", DataType::Integer)])
                    .with_foreign_key(on_delete(upper, fk(&["pid"], "p", &["id"]))),
                table("g", &[("cid", DataType::Integer)])
                    .with_foreign_key(on_delete(FkAction::Cascade, fk(&["cid"], "c", &["id"]))),
            ])
        };
        let cascading = chain(FkAction::Cascade);
        assert!(present(FkShape::CascadeChain, &cascading));
        assert_eq!(
            table_names(FkShape::CascadeChain, &cascading),
            ["c", "g", "p"]
        );
        assert!(!present(FkShape::CascadeChain, &chain(FkAction::Restrict)));

        // A self-referencing CASCADE child is not a second level.
        let self_cascade = schema(vec![
            table("p", &[]),
            table(
                "c",
                &[("pid", DataType::Integer), ("up", DataType::Integer)],
            )
            .with_foreign_key(on_delete(FkAction::Cascade, fk(&["pid"], "p", &["id"])))
            .with_foreign_key(on_delete(FkAction::Cascade, fk(&["up"], "c", &["id"]))),
        ]);
        assert!(!present(FkShape::CascadeChain, &self_cascade));
    }

    #[test]
    fn restrict_cascade_siblings_need_both_actions_on_one_parent() {
        let siblings = |second: FkAction| {
            schema(vec![
                table("p", &[]),
                table("r", &[("pid", DataType::Integer)])
                    .with_foreign_key(on_delete(FkAction::Restrict, fk(&["pid"], "p", &["id"]))),
                table("k", &[("pid", DataType::Integer)])
                    .with_foreign_key(on_delete(second, fk(&["pid"], "p", &["id"]))),
            ])
        };
        let both = siblings(FkAction::Cascade);
        assert!(present(FkShape::RestrictCascadeSiblings, &both));
        assert_eq!(
            table_names(FkShape::RestrictCascadeSiblings, &both),
            ["k", "p", "r"]
        );
        assert!(!present(
            FkShape::RestrictCascadeSiblings,
            &siblings(FkAction::Restrict)
        ));
    }

    #[test]
    fn self_reference_needs_a_foreign_key_to_the_table_itself() {
        let own = schema(vec![
            table("t", &[("up", DataType::Integer)]).with_foreign_key(fk(&["up"], "t", &["id"])),
        ]);
        assert!(present(FkShape::SelfReference, &own));
        let other = parent_and_child(&[("x", DataType::Integer)], fk(&["x"], "p", &["id"]));
        assert!(!present(FkShape::SelfReference, &other));
    }

    #[test]
    fn mutual_reference_needs_foreign_keys_both_ways() {
        let a = table("a", &[("bid", DataType::Integer)]).with_foreign_key(fk(&["bid"], "b", &[]));
        let b = table("b", &[("aid", DataType::Integer)]);
        let one_way = schema(vec![a.clone(), b.clone()]);
        assert!(!present(FkShape::MutualReference, &one_way));
        let both_ways = schema(vec![a, b.with_foreign_key(fk(&["aid"], "a", &["id"]))]);
        assert!(present(FkShape::MutualReference, &both_ways));
        assert_eq!(
            table_names(FkShape::MutualReference, &both_ways),
            ["a", "b"]
        );
    }

    #[test]
    fn set_default_child_needs_a_set_default_action() {
        let on_update = ForeignKey {
            on_update: FkAction::SetDefault,
            ..fk(&["x"], "p", &["id"])
        };
        let set_default = parent_and_child(&[("x", DataType::Integer)], on_update);
        assert!(present(FkShape::SetDefaultChild, &set_default));
        let set_null = parent_and_child(
            &[("x", DataType::Integer)],
            on_delete(FkAction::SetNull, fk(&["x"], "p", &["id"])),
        );
        assert!(!present(FkShape::SetDefaultChild, &set_null));
    }

    #[test]
    fn cross_type_in_sqlite_needs_another_affinity() {
        let text_to_integer = parent_and_child(&[("x", DataType::Text)], fk(&["x"], "p", &["id"]));
        assert!(present(FkShape::CrossType, &text_to_integer));
        // Through the omitted parent columns, to the primary key.
        let implicit = parent_and_child(&[("x", DataType::Real)], fk(&["x"], "p", &[]));
        assert!(present(FkShape::CrossType, &implicit));
        let same = parent_and_child(&[("x", DataType::Integer)], fk(&["x"], "p", &["id"]));
        assert!(!present(FkShape::CrossType, &same));
    }

    #[test]
    fn deferred_child_needs_a_deferred_foreign_key() {
        let deferred = ForeignKey {
            deferred: true,
            ..fk(&["x"], "p", &["id"])
        };
        assert!(present(
            FkShape::DeferredChild,
            &parent_and_child(&[("x", DataType::Integer)], deferred)
        ));
        assert!(!present(
            FkShape::DeferredChild,
            &parent_and_child(&[("x", DataType::Integer)], fk(&["x"], "p", &["id"]))
        ));
    }

    #[test]
    fn trigger_on_key_table_needs_a_trigger_on_a_parent_or_a_child() {
        use crate::schema::Trigger;
        let tables = || {
            vec![
                table("p", &[]),
                table("c", &[("pid", DataType::Integer)]).with_foreign_key(fk(
                    &["pid"],
                    "p",
                    &["id"],
                )),
                table("u", &[]),
            ]
        };
        let with_trigger = |trigger: Trigger| {
            tables()
                .into_iter()
                .fold(SchemaBuilder::new(), SchemaBuilder::table)
                .trigger(trigger)
                .build()
        };
        for target in ["p", "c"] {
            let schema = with_trigger(Trigger::new("trg", target));
            assert!(present(FkShape::TriggerOnKeyTable, &schema), "{target}");
            assert_eq!(table_names(FkShape::TriggerOnKeyTable, &schema), ["c", "p"]);
        }
        // A TEMP trigger fires on the main table of its name.
        let temp = with_trigger(Trigger::new("trg", "p").in_database("temp"));
        assert!(present(FkShape::TriggerOnKeyTable, &temp));
        let unrelated = with_trigger(Trigger::new("trg", "u"));
        assert!(!present(FkShape::TriggerOnKeyTable, &unrelated));
        assert!(!present(FkShape::TriggerOnKeyTable, &schema(tables())));
    }
}
