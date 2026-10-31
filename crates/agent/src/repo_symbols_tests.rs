use std::path::Path;

use super::{extract, Language, Symbol, SymbolKind};

/// `(line, kind, name, parent)` per symbol.
fn outline(language: Language, source: &str) -> Vec<(usize, SymbolKind, String, Option<String>)> {
    extract(language, source)
        .into_iter()
        .map(
            |Symbol {
                 line,
                 kind,
                 name,
                 parent,
                 ..
             }| (line, kind, name, parent),
        )
        .collect()
}

fn item(line: usize, kind: SymbolKind, name: &str) -> (usize, SymbolKind, String, Option<String>) {
    (line, kind, name.to_owned(), None)
}

fn method(line: usize, name: &str, parent: &str) -> (usize, SymbolKind, String, Option<String>) {
    (
        line,
        SymbolKind::Method,
        name.to_owned(),
        Some(parent.to_owned()),
    )
}

#[test]
fn languages_are_chosen_by_extension() {
    assert_eq!(Language::of(Path::new("a/b.rs")), Some(Language::Rust));
    assert_eq!(Language::of(Path::new("a.tsx")), Some(Language::TypeScript));
    assert_eq!(Language::of(Path::new("a.mjs")), Some(Language::JavaScript));
    assert_eq!(Language::of(Path::new("a.py")), Some(Language::Python));
    assert_eq!(Language::of(Path::new("a.go")), Some(Language::Go));
    assert_eq!(Language::of(Path::new("a.swift")), Some(Language::Swift));
    assert_eq!(Language::of(Path::new("README.md")), None);
    assert_eq!(Language::of(Path::new("Makefile")), None);
}

#[test]
fn rust_items_methods_and_impls_at_the_top_level_only() {
    let source = r##"//! Module docs mention fn not_a_symbol()
use std::fmt;

/// A config.
#[derive(Debug)]
pub struct Config {
    pub name: String,
}

pub(crate) enum Mode { Fast, Slow }

pub trait Load {
    fn load(&self) -> String;
    fn reload(&self) {}
}

impl<T: Clone> fmt::Display for Wrapper<T>
where
    T: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fixture = r#"
fn inside_a_raw_string() {}
"#;
        let brace = '{';
        fn nested_helper() {}
        write!(f, "{fixture}{brace}")
    }
}

impl Config {
    pub async fn new(name: &str) -> Self {
        Self { name: name.into() }
    }

    pub(crate) const fn limit() -> usize { 3 }
}

pub const LIMIT: usize = 3;
static mut COUNTER: u32 = 0;
pub type Alias<'a> = &'a str;
pub mod nested;
pub mod inline {
    pub fn not_top_level() {}
}
macro_rules! shout { () => {} }
pub unsafe extern "C" fn callback() {}

#[cfg(test)]
mod tests;
"##;
    assert_eq!(
        outline(Language::Rust, source),
        vec![
            item(6, SymbolKind::Struct, "Config"),
            item(10, SymbolKind::Enum, "Mode"),
            item(12, SymbolKind::Trait, "Load"),
            method(13, "load", "Load"),
            method(14, "reload", "Load"),
            item(17, SymbolKind::Impl, "fmt::Display for Wrapper<T>"),
            method(21, "fmt", "fmt::Display for Wrapper<T>"),
            item(31, SymbolKind::Impl, "Config"),
            method(32, "new", "Config"),
            method(36, "limit", "Config"),
            item(39, SymbolKind::Const, "LIMIT"),
            item(40, SymbolKind::Const, "COUNTER"),
            item(41, SymbolKind::Type, "Alias"),
            item(43, SymbolKind::Module, "inline"),
            item(46, SymbolKind::Macro, "shout"),
            item(47, SymbolKind::Function, "callback"),
        ]
    );
    let symbols = extract(Language::Rust, source);
    assert_eq!(symbols[0].signature, "pub struct Config");
    assert_eq!(
        symbols[6].signature,
        "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result"
    );
}

#[test]
fn typescript_functions_classes_types_and_exported_bindings() {
    let source = r#"import { x } from "./x";

export interface Props {
  title: string;
}

export type Mode = "a" | "b";
type Pair<T> = [T, T];

export enum Color { Red, Blue }

export default async function loadPage(id: string): Promise<void> {
  const inner = () => 1;
  return;
}

export const formatTitle = (title: string): string => title.trim();
export const handler = async (event) => {
  console.log(`template { with brace`);
};
export const LIMIT = 10;
const local = 3;

export class Store extends Base {
  private items: string[] = [];
  constructor(private readonly api: Api) {
    super();
  }
  async fetchAll(): Promise<void> {
    if (this.items) {
      return;
    }
  }
  static create() { return new Store(); }
  onChange = (value: string) => {
    this.value = value;
  };
}

export function Page() {
  return <p>Don't break the depth {value}</p>;
}

function helper() {}
"#;
    assert_eq!(
        outline(Language::TypeScript, source),
        vec![
            item(3, SymbolKind::Interface, "Props"),
            item(7, SymbolKind::Type, "Mode"),
            item(8, SymbolKind::Type, "Pair"),
            item(10, SymbolKind::Enum, "Color"),
            item(12, SymbolKind::Function, "loadPage"),
            item(17, SymbolKind::Function, "formatTitle"),
            item(18, SymbolKind::Function, "handler"),
            item(21, SymbolKind::Const, "LIMIT"),
            item(24, SymbolKind::Class, "Store"),
            method(26, "constructor", "Store"),
            method(29, "fetchAll", "Store"),
            method(34, "create", "Store"),
            method(35, "onChange", "Store"),
            item(40, SymbolKind::Function, "Page"),
            item(44, SymbolKind::Function, "helper"),
        ]
    );
}

#[test]
fn python_functions_classes_methods_and_constants() {
    let source = r#""""Module docs.

def not_a_symbol():
"""
import os

MAX_ITEMS = 10

@dataclass
class Store(Base):
    """Docs."""

    limit = 3

    def __init__(self, path):
        self.path = path

        def inner():
            pass

    @property
    async def items(self) -> list:
        return []


async def main(argv: list[str]) -> int:
    return 0

def helper(
    a,
    b,
):
    pass
"#;
    assert_eq!(
        outline(Language::Python, source),
        vec![
            item(7, SymbolKind::Const, "MAX_ITEMS"),
            item(10, SymbolKind::Class, "Store"),
            method(15, "__init__", "Store"),
            method(22, "items", "Store"),
            item(26, SymbolKind::Function, "main"),
            item(29, SymbolKind::Function, "helper"),
        ]
    );
    assert_eq!(
        extract(Language::Python, source)[4].signature,
        "async def main(argv: list[str]) -> int"
    );
}

#[test]
fn go_functions_methods_and_types() {
    let source = r#"package store

import "fmt"

const Limit = 3
var internal = 1

type Store struct {
	items []string
}

type Loader interface {
	Load() error
}

type (
	ID   string
	Pair struct{ A, B int }
)

func New(path string) *Store {
	query := `
func notASymbol() {
`
	return &Store{}
}

func (s *Store) Load() error {
	return nil
}

func (Store) Name() string { return "store" }

func Map[T any](items []T) []T { return items }
"#;
    assert_eq!(
        outline(Language::Go, source),
        vec![
            item(5, SymbolKind::Const, "Limit"),
            item(8, SymbolKind::Struct, "Store"),
            item(12, SymbolKind::Interface, "Loader"),
            item(17, SymbolKind::Type, "ID"),
            item(18, SymbolKind::Struct, "Pair"),
            item(21, SymbolKind::Function, "New"),
            method(28, "Load", "Store"),
            method(32, "Name", "Store"),
            item(34, SymbolKind::Function, "Map"),
        ]
    );
}

#[test]
fn swift_types_extensions_and_methods() {
    let source = r#"import SwiftUI

@MainActor
final class AppModel: ObservableObject {
    @Published var count = 0
    init(count: Int) {
        self.count = count
    }
    func increment() {
        let text = """
        func notASymbol() {
        """
    }
}

struct ContentView: View {
    var body: some View { Text("hi") }
    private func label() -> String { "x" }
}

extension AppModel {
    static func preview() -> AppModel { AppModel(count: 1) }
}

protocol Loader {
    func load() async throws
}

func topLevel() {}
"#;
    assert_eq!(
        outline(Language::Swift, source),
        vec![
            item(4, SymbolKind::Class, "AppModel"),
            method(6, "init", "AppModel"),
            method(9, "increment", "AppModel"),
            item(16, SymbolKind::Struct, "ContentView"),
            method(18, "label", "ContentView"),
            item(21, SymbolKind::Extension, "AppModel"),
            method(22, "preview", "AppModel"),
            item(25, SymbolKind::Protocol, "Loader"),
            method(26, "load", "Loader"),
            item(29, SymbolKind::Function, "topLevel"),
        ]
    );
}

#[test]
fn long_signatures_are_cut() {
    let params: Vec<String> = (0..60).map(|i| format!("a{i}: u8")).collect();
    let source = format!("pub fn wide({}) {{}}\n", params.join(", "));
    let symbols = extract(Language::Rust, &source);
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].signature.chars().count(), super::MAX_SIGNATURE);
    assert!(symbols[0].signature.ends_with('…'));
}
