//! A file's definitions for the symbol index (story 197).

use reviewer_structure::{DefinitionKind, definitions, indexes_definitions};

use DefinitionKind::*;

fn listed(path: &str, text: &str) -> Vec<(DefinitionKind, String, u32, u32)> {
    definitions(path, text)
        .expect("a language the engine parses")
        .into_iter()
        .map(|d| (d.kind, d.qualified, d.start_line, d.end_line))
        .collect()
}

#[test]
fn python_classes_functions_methods_fields_and_constants() {
    let text = r#"MAX_SHIFTS = 3
shift_ids, others = [], []


class Shift(Base):
    starts_at: Mapped[datetime] = mapped_column()
    note: str

    @property
    def length(self):
        return 1


def plan(shifts):
    def inner():
        return 0
    return inner
"#;
    assert_eq!(
        listed("app/shifts.py", text),
        [
            (Variable, "MAX_SHIFTS".into(), 1, 1),
            (Variable, "shift_ids".into(), 2, 2),
            (Variable, "others".into(), 2, 2),
            (Class, "Shift".into(), 5, 11),
            (Field, "Shift.starts_at".into(), 6, 6),
            (Field, "Shift.note".into(), 7, 7),
            (Method, "Shift.length".into(), 9, 11),
            (Function, "plan".into(), 14, 17),
        ]
    );
    let names: Vec<String> = definitions("app/shifts.py", text)
        .unwrap()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert!(names.contains(&"starts_at".to_owned()));
}

#[test]
fn typescript_declarations_with_their_kinds() {
    let text = r#"export interface Shift {
  id: string;
}
export type ShiftId = string;
export enum Kind { Day, Night }
export const LIMIT = 3;
export function useShifts() {
  return [];
}
export const ShiftRow = () => <div />;
class Planner {
  plan() {
    return 1;
  }
}
"#;
    let found = listed("src/shifts.tsx", text);
    let kinds: Vec<(DefinitionKind, &str)> = found
        .iter()
        .map(|(kind, name, _, _)| (*kind, name.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            (Interface, "Shift"),
            (Type, "ShiftId"),
            (Enum, "Kind"),
            (Variable, "LIMIT"),
            (Hook, "useShifts"),
            (Component, "ShiftRow"),
            (Class, "Planner"),
            (Method, "Planner.plan"),
        ]
    );
    assert_eq!(found[0].2..=found[0].3, 1..=3);
}

#[test]
fn a_part_that_does_not_parse_keeps_the_rest() {
    let text = "def ok():\n    return 1\n\n\ndef broken(:\n    pass\n\n\nclass Fine:\n    pass\n";
    let found = listed("app/mixed.py", text);
    assert!(
        found
            .iter()
            .any(|(kind, name, ..)| *kind == Function && name == "ok")
    );
    assert!(
        found
            .iter()
            .any(|(kind, name, ..)| *kind == Class && name == "Fine")
    );
}

#[test]
fn only_languages_the_engine_parses() {
    assert!(indexes_definitions("app/models.py"));
    assert!(indexes_definitions("web/src/App.tsx"));
    assert!(!indexes_definitions("README.md"));
    assert_eq!(definitions("config.yaml", "a: 1\n"), None);
}
