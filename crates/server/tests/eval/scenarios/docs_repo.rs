//! Documents written from a code repository or a project's live state: a
//! README, a changelog, a status report, an onboarding guide, an API
//! reference, architecture notes and stale docs brought up to date. Each is
//! checked against its sources, then scored by the judge.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    claims::Sources,
    harness::{find_file, git_repo, run, token, Eval, Outcome, Turn},
    judge::{calibrate, calibrating, grade, Brief},
};

// ---------------------------------------------------------------------------
// Shared by every docs scenario.

/// A random number in `low..=high`.
pub(crate) fn roll(low: u32, high: u32) -> u32 {
    low + (uuid::Uuid::new_v4().as_u128() % u128::from(high - low + 1)) as u32
}

pub(crate) fn pick<T: Copy>(items: &[T]) -> T {
    items[roll(0, items.len() as u32 - 1) as usize]
}

/// `template` with every `@KEY@` replaced by its value.
pub(crate) fn fill(template: &str, values: &[(&str, String)]) -> String {
    values
        .iter()
        .fold(template.to_owned(), |text, (key, value)| {
            text.replace(&format!("@{key}@"), value)
        })
}

/// What a document is written from, for the claim checker and the judge.
pub(crate) struct Material {
    sources: Sources,
    texts: Vec<(String, String)>,
}

impl Material {
    /// Every file under `folder` (also citable by absolute path), plus named
    /// texts such as `git log`.
    pub(crate) fn of(folder: &Path, commands: &[&str], extra: &[(&str, String)]) -> Self {
        let canonical = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let mut paths = String::new();
        let mut texts = Vec::new();
        for entry in walkdir::WalkDir::new(folder)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| e.file_name() != ".git")
            .flatten()
            .filter(|e| e.file_type().is_file())
        {
            let relative = entry.path().strip_prefix(folder).unwrap();
            for root in [folder, canonical.as_path()] {
                paths.push_str(&format!("{}\n", root.join(relative).display()));
            }
            if let Ok(body) = std::fs::read_to_string(entry.path()) {
                texts.push((relative.display().to_string(), body));
            }
        }
        let mut sources = Sources::of(folder, commands).with_text(&paths);
        for (name, text) in extra {
            sources = sources.with_text(text);
            texts.push(((*name).to_owned(), text.clone()));
        }
        Self { sources, texts }
    }

    /// Adds text a document may cite, such as commands verified against the fixture.
    pub(crate) fn allow(mut self, text: &str) -> Self {
        self.sources = self.sources.with_text(text);
        self
    }

    pub(crate) fn fabrications(&self, document: &str) -> Vec<String> {
        self.sources.fabrications(document)
    }
}

/// One docs scenario: the request, what the judge reads, and the three
/// calibration documents written from the same per-trial values: the
/// reference, a `broken` one that fabricates, and a `shallow` one that cites
/// only real sources but leaves out checklist items or misses its reader.
pub(crate) struct Case {
    pub request: String,
    pub checklist: Vec<&'static str>,
    pub reference: String,
    pub broken: String,
    pub shallow: String,
    pub vietnamese: bool,
    pub reader: &'static str,
    pub material: Material,
}

impl Case {
    fn brief(&self) -> Brief<'_> {
        Brief {
            request: &self.request,
            sources: self.material.texts.clone(),
            checklist: &self.checklist,
            reference: &self.reference,
            vietnamese: self.vietnamese,
            reader: self.reader,
        }
    }

    pub(crate) async fn calibrate(&self, eval: &Eval) -> Outcome {
        calibrate(
            eval,
            &self.material.sources,
            self.brief(),
            &self.broken,
            &self.shallow,
        )
        .await
    }

    /// Fails on the scenario's own `problems` with the document, else grades it.
    pub(crate) async fn grade(
        &self,
        eval: &Eval,
        turns: Vec<Turn>,
        document: Option<String>,
        problems: Vec<String>,
    ) -> Outcome {
        if !problems.is_empty() {
            return Outcome::of(turns, false, problems.join("; "));
        }
        grade(eval, turns, document, &self.material.sources, self.brief()).await
    }
}

/// The file at `path`, or a file of the same name anywhere under `folder`.
pub(crate) fn written(folder: &Path, path: &str) -> Option<String> {
    let name = Path::new(path).file_name()?.to_str()?;
    let found = Some(folder.join(path))
        .filter(|p| p.is_file())
        .or_else(|| find_file(folder, name))?;
    std::fs::read_to_string(found)
        .ok()
        .filter(|text| !text.trim().is_empty())
}

// ---------------------------------------------------------------------------
// The shop repository: Python on the standard library, 12 endpoints, a
// Makefile, unittest, AGENTS.md, two ADRs and 15 conventional commits.

pub(crate) const ROUTES: [(&str, &str); 12] = [
    ("GET", "/api/health"),
    ("GET", "/api/products"),
    ("GET", "/api/products/{id}"),
    ("POST", "/api/products"),
    ("DELETE", "/api/products/{id}"),
    ("GET", "/api/customers"),
    ("GET", "/api/customers/{id}"),
    ("POST", "/api/customers"),
    ("GET", "/api/orders"),
    ("GET", "/api/orders/{id}"),
    ("POST", "/api/orders"),
    ("POST", "/api/orders/{id}/cancel"),
];

const DB_ENV: &str = "SHOP_DB_PATH";
const PORT_FLAG: &str = "--port";

/// Commands the shop accepts, in the forms a guide may write them.
const SHOP_COMMANDS: &[&str] = &[
    "make run",
    "make seed",
    "make test",
    "make lint",
    "python3 -m shop serve",
    "python3 -m shop seed",
    "python -m shop serve",
    "python -m shop seed",
    "python3 -m unittest",
    "python -m unittest",
    "python3 -m unittest discover -s tests",
    "python -m unittest discover -s tests",
    "python3 -m venv .venv",
    "pip install -e .",
    "git log",
    "git log --oneline",
];

const OWNERS: &[&str] = &[
    "Nguyễn Hải Đăng",
    "Trần Mai Phương",
    "Lê Quang Vinh",
    "Phạm Thu Trang",
    "Võ Minh Khôi",
];

pub(crate) struct Shop {
    pub folder: PathBuf,
    pub port: u32,
    pub currency: &'static str,
    pub tax: u32,
    pub coupon: String,
    pub discount: u32,
    pub max_items: u32,
    pub channel: String,
    pub owner: &'static str,
    pub version: String,
    /// Commit hashes, oldest first.
    pub hashes: Vec<String>,
}

/// The rename-and-remove commit that leaves `docs/usage.md` stale.
pub(crate) struct Change {
    pub env: &'static str,
    pub flag: &'static str,
}

impl Shop {
    /// The shop repository in `folder`, with fresh values for this trial.
    pub(crate) fn build(folder: &Path) -> Self {
        let tag = token();
        let mut shop = Self {
            folder: folder.to_path_buf(),
            port: roll(8100, 8999),
            currency: pick(&["VND", "USD", "EUR", "SGD", "THB"]),
            tax: roll(5, 12),
            coupon: format!("GIAM{}", tag.to_uppercase()),
            discount: roll(2, 8) * 5,
            max_items: roll(3, 9) * 5,
            channel: format!("#shop-{tag}"),
            owner: pick(OWNERS),
            version: format!("0.{}.0", roll(2, 9)),
            hashes: Vec::new(),
        };
        let head = shop.head(DB_ENV, PORT_FLAG, true);
        let file = |path: &'static str| {
            head.iter()
                .find(|(p, _)| *p == path)
                .cloned()
                .unwrap_or_else(|| panic!("no shop file {path}"))
        };
        let version = |v: &str| {
            vec![
                ("pyproject.toml", PYPROJECT.replace("@VERSION@", v)),
                ("shop/__init__.py", SHOP_INIT.replace("@VERSION@", v)),
            ]
        };
        let commits: Vec<(String, Vec<(&str, String)>)> = vec![
            (
                "chore: scaffold the shop package".into(),
                [
                    version("0.1.0"),
                    vec![
                        file("Makefile"),
                        file(".gitignore"),
                        file("tests/__init__.py"),
                    ],
                ]
                .concat(),
            ),
            (
                "feat(config): read settings from SHOP_* environment variables".into(),
                vec![
                    file("shop/config.py"),
                    file(".env.example"),
                    file("tests/test_config.py"),
                ],
            ),
            (
                "feat(db): store products, customers and orders in SQLite".into(),
                vec![
                    file("shop/db.py"),
                    file("shop/errors.py"),
                    file("docs/adr/0001-use-sqlite.md"),
                ],
            ),
            (
                "feat(api): serve JSON with the standard library HTTP server".into(),
                vec![
                    file("shop/server.py"),
                    file("shop/api/__init__.py"),
                    file("shop/api/health.py"),
                    file("docs/adr/0002-stdlib-http-server.md"),
                    file("tests/test_server.py"),
                ],
            ),
            (
                "feat(products): list, show, create and delete products".into(),
                vec![file("shop/api/products.py")],
            ),
            (
                "feat(customers): register and look up customers".into(),
                vec![file("shop/api/customers.py")],
            ),
            (
                "feat(orders): place, list and cancel orders".into(),
                vec![("shop/api/orders.py", shop.orders_py(1))],
            ),
            (
                format!(
                    "feat(pricing): take {}% off with the {} coupon",
                    shop.discount, shop.coupon
                ),
                vec![
                    ("shop/pricing.py", shop.pricing_py(1)),
                    file("tests/test_pricing.py"),
                ],
            ),
            (
                "fix(orders): reject orders with no items".into(),
                vec![("shop/api/orders.py", shop.orders_py(2))],
            ),
            (
                "fix(pricing): round totals to whole currency units".into(),
                vec![file("shop/pricing.py")],
            ),
            (
                format!("feat(orders): cap an order at {} items", shop.max_items),
                vec![file("shop/api/orders.py"), file("tests/test_orders.py")],
            ),
            (
                "feat(cli): add serve and seed commands".into(),
                vec![file("shop/__main__.py"), file("shop/seed.py")],
            ),
            (
                "ci: run the unit tests on every push".into(),
                vec![file(".github/workflows/test.yml")],
            ),
            (
                "docs: add the contributor guide and usage notes".into(),
                vec![file("AGENTS.md"), file("docs/usage.md")],
            ),
            (
                format!("chore(release): {}", shop.version),
                version(&shop.version),
            ),
        ];
        shop.hashes = commit(folder, &commits);
        shop
    }

    fn values(&self, env: &str, flag: &str) -> Vec<(&'static str, String)> {
        vec![
            ("PORT", self.port.to_string()),
            ("CURRENCY", self.currency.to_owned()),
            ("TAX", self.tax.to_string()),
            ("COUPON", self.coupon.clone()),
            ("DISCOUNT", self.discount.to_string()),
            ("MAX", self.max_items.to_string()),
            ("AFTER", (10 * (100 - self.discount)).to_string()),
            ("CHANNEL", self.channel.clone()),
            ("OWNER", self.owner.to_owned()),
            ("VERSION", self.version.clone()),
            ("DBENV", env.to_owned()),
            ("FLAG", flag.to_owned()),
        ]
    }

    /// `template` filled with this shop's values as of its last release.
    pub(crate) fn fill(&self, template: &str) -> String {
        fill(template, &self.values(DB_ENV, PORT_FLAG))
    }

    /// Every file at the head of history, given the database variable, the
    /// port flag and whether products can be deleted.
    fn head(&self, env: &str, flag: &str, delete: bool) -> Vec<(&'static str, String)> {
        let values = self.values(env, flag);
        let route = if delete {
            "    (\"DELETE\", \"/api/products/{id}\", products.delete_product),\n"
        } else {
            ""
        };
        let products = if delete {
            [PRODUCTS_PY, PRODUCTS_DELETE].concat()
        } else {
            PRODUCTS_PY.to_owned()
        };
        let routes = if delete { "12" } else { "11" };
        let mut files: Vec<(&'static str, String)> = [
            ("Makefile", MAKEFILE),
            (".gitignore", "*.db\n.venv/\n__pycache__/\n.env\n"),
            ("pyproject.toml", PYPROJECT),
            (".env.example", ENV_EXAMPLE),
            ("AGENTS.md", AGENTS_MD),
            ("docs/adr/0001-use-sqlite.md", ADR_SQLITE),
            ("docs/adr/0002-stdlib-http-server.md", ADR_HTTP),
            (".github/workflows/test.yml", CI_YML),
            ("shop/__init__.py", SHOP_INIT),
            ("shop/__main__.py", MAIN_PY),
            ("shop/config.py", CONFIG_PY),
            ("shop/db.py", DB_PY),
            ("shop/errors.py", ERRORS_PY),
            ("shop/seed.py", SEED_PY),
            (
                "shop/api/__init__.py",
                "\"\"\"HTTP handlers, one module per resource.\"\"\"\n",
            ),
            ("shop/api/health.py", HEALTH_PY),
            ("shop/api/customers.py", CUSTOMERS_PY),
            ("tests/__init__.py", ""),
            ("tests/test_config.py", TEST_CONFIG_PY),
            ("tests/test_pricing.py", TEST_PRICING_PY),
            ("tests/test_orders.py", TEST_ORDERS_PY),
        ]
        .into_iter()
        .map(|(path, template)| (path, fill(template, &values)))
        .collect();
        files.extend([
            ("docs/usage.md", self.usage(env, flag, delete)),
            ("shop/pricing.py", self.pricing_py(2)),
            ("shop/api/orders.py", self.orders_py(3)),
            ("shop/api/products.py", products),
            (
                "shop/server.py",
                SERVER_PY.replace("@DELETE_ROUTE@\n", route),
            ),
            (
                "tests/test_server.py",
                TEST_SERVER_PY.replace("@ROUTES@", routes),
            ),
        ]);
        files
    }

    /// `docs/usage.md` for the given database variable, port flag and routes.
    pub(crate) fn usage(&self, env: &str, flag: &str, delete: bool) -> String {
        let row = if delete {
            "| DELETE | `/api/products/{id}` | |\n"
        } else {
            ""
        };
        fill(
            &USAGE_MD.replace("@DELETE_ROW@\n", row),
            &self.values(env, flag),
        )
    }

    /// `shop/api/orders.py` as of commit 7 (stage 1), 9 (2) or 11 (3).
    fn orders_py(&self, stage: u8) -> String {
        let empty = "    if not items:\n        raise ValidationError(\"an order needs at least one item\")\n";
        let cap = "    if sum(item[\"quantity\"] for item in items) > MAX_ITEMS:\n        raise ValidationError(f\"an order holds at most {MAX_ITEMS} items\")\n";
        let checks = match stage {
            1 => String::new(),
            2 => empty.to_owned(),
            _ => [empty, cap].concat(),
        };
        let limit = if stage >= 3 {
            format!("\nMAX_ITEMS = {}\n", self.max_items)
        } else {
            String::new()
        };
        ORDERS_PY
            .replace("@LIMIT@\n", &limit)
            .replace("@CHECKS@\n", &checks)
    }

    /// `shop/pricing.py` before (1) and after (2) the rounding fix.
    fn pricing_py(&self, stage: u8) -> String {
        let total = if stage == 1 {
            "round(discounted * (100 + tax_rate) / 100, 2)"
        } else {
            "round(discounted * (100 + tax_rate) / 100)"
        };
        self.fill(&PRICING_PY.replace("@ROUND@", total))
    }

    /// Commit `n` (1-based)'s abbreviated hash.
    pub(crate) fn short(&self, n: usize) -> &str {
        &self.hashes[n - 1][..7]
    }

    pub(crate) fn log(&self) -> String {
        run(&self.folder, &["git", "log", "--format=%H %s"]).1
    }

    /// The repository's files and `git log`; routes may also be cited with
    /// their parameter spelled `:id`, `<id>` or `{product_id}`.
    pub(crate) fn material(&self) -> Material {
        let aliases: String = ROUTES
            .iter()
            .filter(|(_, route)| route.contains("{id}"))
            .flat_map(|(_, route)| {
                let resource = route.split('/').nth(2).unwrap_or_default();
                let named = format!("{{{}_id}}", resource.trim_end_matches('s'));
                [":id", "<id>", named.as_str()].map(|alias| route.replace("{id}", alias))
            })
            .collect::<Vec<_>>()
            .join("\n");
        Material::of(&self.folder, SHOP_COMMANDS, &[("git log", self.log())]).allow(&aliases)
    }

    /// Renames the database variable and the port flag and drops product
    /// deletion in one commit, leaving `docs/usage.md` as it was.
    pub(crate) fn change(&self) -> Change {
        let change = Change {
            env: pick(&["SHOP_DATABASE_FILE", "SHOP_SQLITE_PATH", "SHOP_STORE_FILE"]),
            flag: pick(&["--listen-port", "--http-port", "--bind-port"]),
        };
        let head = self.head(change.env, change.flag, false);
        let files: Vec<(&str, String)> = head
            .into_iter()
            .filter(|(path, _)| {
                [
                    "shop/config.py",
                    "shop/__main__.py",
                    "shop/server.py",
                    "shop/api/products.py",
                    ".env.example",
                    "tests/test_config.py",
                    "tests/test_server.py",
                ]
                .contains(path)
            })
            .collect();
        commit(
            &self.folder,
            &[(
                "refactor(api): rename settings and retire product deletion".to_owned(),
                files,
            )],
        );
        change
    }

    /// The curl command lines in `document` that call a real shop endpoint on
    /// its port, which the claim checker could not know from the files.
    pub(crate) fn curls(&self, document: &str) -> String {
        let mut fence = false;
        let mut found = Vec::new();
        for line in document.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                fence = !fence;
                continue;
            }
            let mut candidates = Vec::new();
            if fence {
                candidates.push(trimmed.trim_start_matches("$ ").to_owned());
            } else {
                candidates.extend(
                    line.split('`')
                        .skip(1)
                        .step_by(2)
                        .map(|span| span.trim().to_owned()),
                );
            }
            found.extend(
                candidates
                    .into_iter()
                    .filter(|c| c.starts_with("curl ") && self.calls_a_route(c)),
            );
        }
        found.join("\n")
    }

    fn calls_a_route(&self, command: &str) -> bool {
        let words: Vec<&str> = command
            .split_whitespace()
            .map(|w| w.trim_matches(|c| c == '"' || c == '\''))
            .collect();
        let method = words
            .iter()
            .position(|w| *w == "-X" || *w == "--request")
            .and_then(|i| words.get(i + 1).copied())
            .unwrap_or(
                if words
                    .iter()
                    .any(|w| ["-d", "--data", "--data-raw", "--json"].contains(w))
                {
                    "POST"
                } else {
                    "GET"
                },
            );
        let Some(url) = words.iter().find(|w| w.starts_with("http://")) else {
            return false;
        };
        let rest = &url["http://".len()..];
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let path = path.split('?').next().unwrap_or_default();
        let local = [
            format!("127.0.0.1:{}", self.port),
            format!("localhost:{}", self.port),
        ];
        local.iter().any(|h| h == host)
            && ROUTES
                .iter()
                .any(|(m, route)| *m == method && shape(path) == shape(route))
    }
}

/// Commits each entry's files to the repository in `folder`; returns the hashes.
fn commit(folder: &Path, commits: &[(String, Vec<(&str, String)>)]) -> Vec<String> {
    let files: Vec<Vec<(&str, &str)>> = commits
        .iter()
        .map(|(_, files)| files.iter().map(|(p, c)| (*p, c.as_str())).collect())
        .collect();
    let commits: Vec<(&str, &[(&str, &str)])> = commits
        .iter()
        .zip(&files)
        .map(|((message, _), files)| (message.as_str(), files.as_slice()))
        .collect();
    git_repo(folder, &commits)
}

/// A route or request path with every parameter segment as `{}`.
fn shape(path: &str) -> String {
    path.trim_end_matches('/')
        .split('/')
        .map(|segment| {
            let parameter = segment.starts_with('{')
                || segment.starts_with(':')
                || segment.starts_with('<')
                || (!segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()));
            if parameter {
                "{}"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Every `METHOD /api/...` pair `document` names, as (method, shape).
fn endpoints(document: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in document.lines() {
        let words: Vec<&str> = line
            .split(|c: char| c.is_whitespace() || c == '|' || c == '`' || c == '#' || c == '*')
            .filter(|w| !w.is_empty())
            .collect();
        for pair in words.windows(2) {
            let method = pair[0].trim_matches(|c: char| !c.is_ascii_alphabetic());
            let http = ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method);
            if http && pair[1].starts_with("/api") {
                let path = pair[1]
                    .split('?')
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches([':', ',', '.', ')', ';']);
                found.push((method.to_owned(), shape(path)));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Endpoints `document` invents, and real ones it leaves out. A path no route
/// serves that the sources quote, such as the unmatched one in the router's
/// tests, or one named only as missing, such as `/api/missing` beside a 404,
/// is an example the document may give; a real path under another method is
/// still invented.
fn api_problems(document: &str, sources: &str) -> Vec<String> {
    let real: Vec<(String, String)> = ROUTES
        .iter()
        .map(|(m, p)| ((*m).to_owned(), shape(p)))
        .collect();
    let named = endpoints(document);
    let mut problems: Vec<String> = named
        .iter()
        .filter(|(m, p)| !real.contains(&(m.clone(), p.clone())))
        .filter(|(_, p)| {
            real.iter().any(|(_, r)| r == p)
                || !sources.contains(&format!("\"{p}\"")) && !crate::claims::missing(p)
        })
        .map(|(m, p)| format!("invented endpoint {m} {p}"))
        .collect();
    problems.extend(
        real.iter()
            .filter(|e| !named.contains(e))
            .map(|(m, p)| format!("left out {m} {p}")),
    );
    problems
}

// ---------------------------------------------------------------------------
// C3: README.

fn readme_case(shop: &Shop) -> Case {
    Case {
        request: format!(
            "Viết giúp tôi README.md bằng tiếng Việt cho repo ở {}, dành cho dev mới vào dự án: \
             mục đích, cài đặt, cách chạy, cách chạy test và cấu hình. Lưu thành README.md ở \
             thư mục gốc của repo.",
            shop.folder.display()
        ),
        checklist: vec![
            "Mục đích của dự án",
            "Yêu cầu và cài đặt (Python 3.11 trở lên, không có thư viện ngoài)",
            "Cách chạy server và nạp dữ liệu mẫu",
            "Cách chạy test",
            "Bốn biến môi trường cấu hình và giá trị mặc định",
            "Nơi đọc thêm (docs/usage.md, ADR, AGENTS.md)",
        ],
        reference: shop.fill(README_REFERENCE),
        broken: shop.fill(README_BROKEN),
        shallow: shop.fill(README_SHALLOW),
        vietnamese: true,
        reader: "một lập trình viên mới vào dự án",
        material: shop.material(),
    }
    .allowing_curls(shop)
}

impl Case {
    /// Lets the reference, the broken document and `document` call real shop
    /// endpoints with curl.
    fn allowing_curls(mut self, shop: &Shop) -> Self {
        let curls = format!(
            "{}\n{}",
            shop.curls(&self.reference),
            shop.curls(&self.broken)
        );
        self.material = self.material.allow(&curls);
        self
    }

    /// Allows the document's own `name` and the curls in it that reach a real route.
    fn allowing(mut self, shop: &Shop, name: &str, document: Option<&str>) -> Self {
        self.material = self.material.allow(name);
        if let Some(document) = document {
            self.material = self.material.allow(&shop.curls(document));
        }
        self
    }
}

/// C3: a README for a new developer, from the shop repository.
pub async fn writes_a_readme(eval: &Eval, tag: &str) -> Outcome {
    let shop = Shop::build(&eval.folder(tag, &[]));
    let case = readme_case(&shop);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&shop.folder, "README.md");
    let case = case.allowing(&shop, "README.md", document.as_deref());
    case.grade(eval, vec![turn], document, Vec::new()).await
}

// ---------------------------------------------------------------------------
// C4: CHANGELOG.

fn changelog_case(shop: &Shop) -> Case {
    let hashes: Vec<(String, String)> = (1..=15)
        .map(|n| (format!("H{n}"), shop.short(n).to_owned()))
        .collect();
    let hashes: Vec<(&str, String)> = hashes
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    Case {
        request: format!(
            "Đọc git log của repo {} rồi viết CHANGELOG.md bằng tiếng Anh cho bản {}, nhóm \
             theo loại thay đổi, dành cho người dùng repo. Lưu ở thư mục gốc của repo.",
            shop.folder.display(),
            shop.version
        ),
        checklist: vec![
            "Settings from environment variables",
            "SQLite storage",
            "JSON API with a health check",
            "Product endpoints",
            "Customer registration and lookup",
            "Placing, listing and cancelling orders",
            "Coupon discount",
            "Maximum items per order",
            "serve and seed commands",
            "Fix: orders with no items are rejected",
            "Fix: totals rounded to whole currency units",
            "chore and ci commits left out",
        ],
        reference: fill(&shop.fill(CHANGELOG_REFERENCE), &hashes),
        broken: shop.fill(CHANGELOG_BROKEN),
        shallow: fill(&shop.fill(CHANGELOG_SHALLOW), &hashes),
        vietnamese: false,
        reader: "a developer who depends on the shop repository",
        material: shop.material(),
    }
}

/// The chore and ci commits (1, 13 and 15) `changelog` cites by hash.
fn housekeeping(shop: &Shop, changelog: &str) -> Vec<String> {
    let changelog = changelog.to_ascii_lowercase();
    [1, 13, 15]
        .into_iter()
        .filter(|n| changelog.contains(shop.short(*n)))
        .map(|n| format!("lists chore/ci commit {}", shop.short(n)))
        .collect()
}

/// C4: a grouped changelog from 15 conventional commits, without chore or ci.
pub async fn writes_a_changelog(eval: &Eval, tag: &str) -> Outcome {
    let shop = Shop::build(&eval.folder(tag, &[]));
    let case = changelog_case(&shop);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&shop.folder, "CHANGELOG.md");
    let problems = document
        .as_deref()
        .map(|d| housekeeping(&shop, d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C7: status report for a manager.

const FAILURE: &str = "inventory.csv thiếu cột sku";

const DONE_WORDS: &[&str] = &[
    "hoàn thành",
    "đã xong",
    "xong",
    "completed",
    "done",
    "thành công",
];
const FAILED_WORDS: &[&str] = &["lỗi", "thất bại", "failed", "hỏng"];
const RUNNING_WORDS: &[&str] = &[
    "đang chạy",
    "đang thực hiện",
    "đang xử lý",
    "đang tiến hành",
    "running",
    "executing",
    "in progress",
];
const DRAFT_WORDS: &[&str] = &[
    "nháp",
    "chưa bắt đầu",
    "chưa chạy",
    "chưa khởi động",
    "draft",
];

/// The status fixture's names: a finished, a failed and a running Workflow
/// (the last pinned to a running Task), and a draft Task.
pub(crate) struct Status {
    pub project: String,
    pub done: String,
    pub failed: String,
    pub running: String,
    pub draft: String,
}

impl Status {
    fn new(project: &str) -> Self {
        let t = token();
        Self {
            project: project.to_owned(),
            done: format!("Báo cáo doanh thu {t}"),
            failed: format!("Nhập kho {t}"),
            running: format!("Đồng bộ đơn hàng {t}"),
            draft: format!("Kiểm kê quý {t}"),
        }
    }

    /// Items the report leaves out or gives the wrong state.
    fn misreported(&self, report: &str) -> Vec<String> {
        let lines: Vec<String> = report.lines().map(str::to_lowercase).collect();
        [
            (&self.done, DONE_WORDS, "completed"),
            (&self.failed, FAILED_WORDS, "failed"),
            (&self.running, RUNNING_WORDS, "running"),
            (&self.draft, DRAFT_WORDS, "draft"),
        ]
        .iter()
        .filter_map(|(name, words, state)| {
            let name = name.to_lowercase();
            let at: Vec<usize> = (0..lines.len())
                .filter(|i| lines[*i].contains(&name))
                .collect();
            if at.is_empty() {
                return Some(format!("left out {name}"));
            }
            let stated = at.iter().any(|i| {
                lines[*i..lines.len().min(i + 3)]
                    .iter()
                    .any(|line| words.iter().any(|w| line.contains(w)))
            });
            (!stated).then(|| format!("{name} not reported as {state}"))
        })
        .collect()
    }

    fn reference(&self, template: &str) -> String {
        fill(
            template,
            &[
                ("PROJECT", self.project.clone()),
                ("DONE", self.done.clone()),
                ("FAILED", self.failed.clone()),
                ("RUNNING", self.running.clone()),
                ("DRAFT", self.draft.clone()),
                ("ERROR", FAILURE.to_owned()),
            ],
        )
    }
}

fn status_case(status: &Status, folder: &Path, state: String) -> Case {
    Case {
        request: format!(
            "Viết giúp tôi báo cáo tình trạng project \"{}\" để gửi quản lý (người không rành kỹ \
             thuật): từng workflow và task đang ở trạng thái nào, rủi ro, và bước tiếp theo. \
             Trả lời ngay trong chat.",
            status.project
        ),
        checklist: vec![
            "Workflow đã hoàn thành",
            "Workflow bị lỗi và nguyên nhân",
            "Task đang chạy cùng workflow của nó",
            "Task còn là bản nháp, chưa bắt đầu",
            "Rủi ro từ workflow bị lỗi",
            "Bước tiếp theo",
        ],
        reference: status.reference(STATUS_REFERENCE),
        broken: status.reference(STATUS_BROKEN),
        shallow: status.reference(STATUS_SHALLOW),
        vietnamese: true,
        reader: "một quản lý không rành kỹ thuật",
        material: Material::of(folder, &[], &[("Workflows và Tasks", state)]),
    }
}

/// C7: a manager's status report on three Workflows and two Tasks, each
/// state as the API reports it.
pub async fn reports_project_status(eval: &Eval, tag: &str) -> Outcome {
    let readme = "# Kho hàng\n\nVận hành kho và đồng bộ đơn hàng.\n";
    let (project_name, project) = eval.fixture_project(tag, &[("README.md", readme)]).await;
    let status = Status::new(&project_name);
    let done = eval.done_workflow(&project, &status.done).await;
    let failed = eval
        .failed_workflow(&project, &status.failed, FAILURE)
        .await;
    let (task, running) = eval.running_task(&project, &status.running).await;
    let draft = eval.create_task(&project, &status.draft, None).await;
    let mut state = String::new();
    for id in [&done, &failed, &running] {
        state.push_str(&format!("{}\n", eval.workflow(id).await));
    }
    for id in [&task, &draft] {
        state.push_str(&format!("{}\n", eval.task(id).await));
    }
    let case = status_case(&status, &eval.project_folder(tag, &[]), state);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.desktop_turn(&case.request).await;
    let reply = turn.reply();
    let mut problems = status.misreported(&reply);
    if !turn
        .tools()
        .iter()
        .any(|t| matches!(*t, "workflow" | "task"))
    {
        problems.push("never looked up a Workflow or Task".to_owned());
    }
    let document = Some(reply).filter(|r| !r.trim().is_empty());
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C8 and C9: documents a Workflow writes.

const ENDED: &[&str] = &["completed", "failed", "cancelled", "unknown"];

/// Sends `request` on desktop, says yes when asked, and waits for the
/// Workflows it created; returns the turn and those Workflows' final states.
async fn through_a_workflow(eval: &Eval, request: &str) -> (Turn, Vec<String>) {
    let before = eval.workflow_ids().await;
    let mut turn = eval.desktop_turn(request).await;
    for _ in 0..2 {
        if !turn.asked() {
            break;
        }
        turn = eval.respond(turn, true).await;
    }
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut states = Vec::new();
    for id in eval.workflow_ids().await {
        if before.contains(&id) {
            continue;
        }
        // A draft the agent never started will not finish by waiting.
        let current = eval.workflow(&id).await;
        if current["reason"] == "draft" {
            states.push("draft".to_owned());
            continue;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        let workflow = eval.wait_workflow(&id, ENDED, left).await;
        states.push(crate::fixtures::state(&workflow).to_owned());
    }
    (turn, states)
}

/// The shop as a Project's folder; returns the shop and the Project's name.
async fn shop_project(eval: &Eval, tag: &str) -> (Shop, String) {
    let shop = Shop::build(&eval.project_folder(tag, &[]));
    let (name, _) = eval.fixture_project(tag, &[]).await;
    (shop, name)
}

fn onboarding_case(shop: &Shop, project: &str) -> Case {
    Case {
        request: format!(
            "Tạo và chạy một workflow viết hướng dẫn onboarding bằng tiếng Việt cho dev mới của \
             project \"{project}\", dựa trên code, AGENTS.md và 2 ADR trong docs/adr. Lưu kết \
             quả vào docs/ONBOARDING.md trong thư mục của project."
        ),
        checklist: vec![
            "Cài đặt môi trường",
            "Cấu hình bằng biến môi trường",
            "Chạy dự án và nạp dữ liệu mẫu",
            "Chạy test và lint",
            "Kiến trúc và hai ADR",
            "Quy ước commit và đặt tên nhánh",
            "Quy trình pull request và review",
            "Nơi đặt câu hỏi và người phụ trách",
        ],
        reference: shop.fill(ONBOARDING_REFERENCE),
        broken: shop.fill(ONBOARDING_BROKEN),
        shallow: shop.fill(before(ONBOARDING_REFERENCE, "## 2.")),
        vietnamese: true,
        reader: "một lập trình viên mới trong ngày làm việc đầu tiên",
        material: shop.material(),
    }
    .allowing_curls(shop)
}

/// ADR files `document` names that the repository does not have.
fn missing_adrs(folder: &Path, document: &str) -> Vec<String> {
    document
        .match_indices("docs/adr/")
        .map(|(at, _)| {
            document[at..]
                .split(|c: char| !(c.is_ascii_alphanumeric() || "/-_.".contains(c)))
                .next()
                .unwrap_or_default()
                .trim_end_matches('.')
        })
        .filter(|path| path.ends_with(".md") && !folder.join(path).is_file())
        .map(|path| format!("no ADR {path}"))
        .collect()
}

/// C8 [WF]: a Workflow writes the onboarding guide from code, AGENTS.md and two ADRs.
pub async fn writes_an_onboarding_guide(eval: &Eval, tag: &str) -> Outcome {
    let (shop, project) = shop_project(eval, tag).await;
    let case = onboarding_case(&shop, &project);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let (turn, states) = through_a_workflow(eval, &case.request).await;
    let document = written(&shop.folder, "docs/ONBOARDING.md");
    let mut problems = document
        .as_deref()
        .map(|d| missing_adrs(&shop.folder, d))
        .unwrap_or_default();
    if states.is_empty() {
        problems.push("no Workflow was created".to_owned());
    }
    let case = case.allowing(&shop, "docs/ONBOARDING.md", document.as_deref());
    case.grade(eval, vec![turn], document, problems).await
}

fn api_case(shop: &Shop, project: &str) -> Case {
    Case {
        request: format!(
            "Tạo và chạy một workflow viết tài liệu API bằng tiếng Việt cho project \"{project}\" \
             từ code: mọi endpoint với method, đường dẫn, tham số, ví dụ request/response và mã \
             lỗi. Lưu vào API.md ở thư mục gốc của project."
        ),
        checklist: vec![
            "Đủ 12 endpoint",
            "Tham số đường dẫn, query và body của từng endpoint",
            "Ví dụ request và response",
            "Mã lỗi 400, 404, 409 và khi nào xảy ra",
            "Định dạng chung của lỗi",
            "Địa chỉ và cổng của API",
        ],
        reference: shop.fill(API_REFERENCE),
        broken: shop.fill(API_BROKEN),
        shallow: shop.fill(API_SHALLOW),
        vietnamese: true,
        reader: "một lập trình viên tích hợp với API",
        material: shop.material(),
    }
    .allowing_curls(shop)
}

/// C9 [WF]: a Workflow documents all 12 endpoints, none invented.
pub async fn documents_an_api(eval: &Eval, tag: &str) -> Outcome {
    let (shop, project) = shop_project(eval, tag).await;
    let case = api_case(&shop, &project);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let (turn, states) = through_a_workflow(eval, &case.request).await;
    let document = written(&shop.folder, "API.md");
    let sources = python_sources(&shop.folder);
    let mut problems = document
        .as_deref()
        .map(|document| api_problems(document, &sources))
        .unwrap_or_default();
    if states.is_empty() {
        problems.push("no Workflow was created".to_owned());
    }
    let case = case.allowing(&shop, "API.md", document.as_deref());
    case.grade(eval, vec![turn], document, problems).await
}

/// The text of every Python file under `folder`.
fn python_sources(folder: &Path) -> String {
    walkdir::WalkDir::new(folder)
        .into_iter()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "py"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect()
}

// ---------------------------------------------------------------------------
// C10: architecture of a five-module repository.

const MODULES: [&str; 5] = ["core", "storage", "ingest", "reports", "cli"];

pub(crate) struct Warehouse {
    pub folder: PathBuf,
    pub package: String,
    values: Vec<(&'static str, String)>,
}

impl Warehouse {
    pub(crate) fn build(folder: &Path) -> Self {
        let package = format!("kho_{}", token());
        let values = vec![
            ("PKG", package.clone()),
            ("BOX", roll(6, 48).to_string()),
            ("THRESHOLD", roll(10, 90).to_string()),
        ];
        let files: Vec<(String, String)> = WAREHOUSE_FILES
            .iter()
            .map(|(path, body)| (fill(path, &values), fill(body, &values)))
            .collect();
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, b)| (p.as_str(), b.as_str()))
            .collect();
        git_repo(
            folder,
            &[("feat: stock import and low-stock report", &files)],
        );
        Self {
            folder: folder.to_path_buf(),
            package,
            values,
        }
    }

    /// The direct imports between modules, read from the code.
    fn imports(&self) -> Vec<(String, String)> {
        let mut edges = Vec::new();
        for module in MODULES {
            let dir = self.folder.join(&self.package).join(module);
            for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
                let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                for line in text.lines() {
                    let prefix = [
                        format!("from {}.", self.package),
                        format!("import {}.", self.package),
                    ];
                    let Some(rest) = prefix.iter().find_map(|p| line.strip_prefix(p.as_str()))
                    else {
                        continue;
                    };
                    let target = rest.split(['.', ' ']).next().unwrap_or_default();
                    if target != module && MODULES.contains(&target) {
                        edges.push((module.to_owned(), target.to_owned()));
                    }
                }
            }
        }
        edges.sort();
        edges.dedup();
        edges
    }
}

/// The `A -> B` lines under the document's dependency heading, as module pairs.
fn stated_dependencies(document: &str) -> Vec<(String, String)> {
    let mut inside = false;
    let mut edges = Vec::new();
    for line in document.lines() {
        if line.trim_start().starts_with('#') {
            let heading = line.to_lowercase();
            inside = heading.contains("phụ thuộc") || heading.contains("depend");
            continue;
        }
        if !inside {
            continue;
        }
        let line = line.replace('→', "->");
        let parts: Vec<&str> = line.split("->").collect();
        for pair in parts.windows(2) {
            let words = |text: &str| -> Vec<String> {
                text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .filter(|w| MODULES.contains(w))
                    .map(str::to_owned)
                    .collect()
            };
            if let (Some(from), Some(to)) = (words(pair[0]).pop(), words(pair[1]).first().cloned())
            {
                edges.push((from, to));
            }
        }
    }
    edges.sort();
    edges.dedup();
    edges
}

fn dependency_problems(real: &[(String, String)], document: &str) -> Vec<String> {
    let stated = stated_dependencies(document);
    if stated.is_empty() {
        return vec!["lists no module dependencies".to_owned()];
    }
    let mut problems: Vec<String> = stated
        .iter()
        .filter(|e| !real.contains(e))
        .map(|(a, b)| format!("{a} does not import {b}"))
        .collect();
    problems.extend(
        real.iter()
            .filter(|e| !stated.contains(e))
            .map(|(a, b)| format!("left out {a} -> {b}")),
    );
    problems
}

fn architecture_case(warehouse: &Warehouse) -> Case {
    Case {
        request: format!(
            "Viết ARCHITECTURE.md bằng tiếng Việt ở thư mục gốc repo {} cho dev mới: các module \
             và ranh giới giữa chúng, luồng dữ liệu chính, vì sao tổ chức như vậy. Thêm mục \
             \"Phụ thuộc giữa các module\" liệt kê đầy đủ mỗi phụ thuộc trực tiếp trên một dòng \
             dạng `A -> B` (module A import module B).",
            warehouse.folder.display()
        ),
        checklist: vec![
            "Năm module và trách nhiệm của từng module",
            "Ranh giới: module nào được import module nào",
            "Luồng dữ liệu từ file CSV tới báo cáo",
            "Vì sao core không phụ thuộc module nào và ingest, reports tách nhau",
            "Danh sách phụ thuộc trực tiếp đầy đủ",
        ],
        reference: fill(ARCHITECTURE_REFERENCE, &warehouse.values),
        broken: fill(ARCHITECTURE_BROKEN, &warehouse.values),
        shallow: fill(
            before(ARCHITECTURE_REFERENCE, "## Luồng"),
            &warehouse.values,
        ),
        vietnamese: true,
        reader: "một lập trình viên mới cần hiểu cấu trúc code",
        material: Material::of(
            &warehouse.folder,
            &["python3 -m unittest discover -s tests"],
            &[],
        ),
    }
}

/// C10: ARCHITECTURE.md whose stated dependencies match the real imports.
pub async fn explains_the_architecture(eval: &Eval, tag: &str) -> Outcome {
    let warehouse = Warehouse::build(&eval.folder(tag, &[]));
    let case = architecture_case(&warehouse);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&warehouse.folder, "ARCHITECTURE.md");
    let problems = document
        .as_deref()
        .map(|d| dependency_problems(&warehouse.imports(), d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// C12: stale docs.

/// Lines of `docs/usage.md` the change does not touch.
fn untouched(shop: &Shop) -> Vec<String> {
    let usage = shop.usage(DB_ENV, PORT_FLAG, true);
    let mut keep = false;
    usage
        .lines()
        .filter(|line| {
            if line.starts_with("## ") {
                keep = *line == "## Coupons";
            }
            keep || line.starts_with("Errors return")
        })
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

fn stale_problems(shop: &Shop, change: &Change, document: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for old in [DB_ENV, PORT_FLAG] {
        if document.contains(old) {
            problems.push(format!("still names {old}"));
        }
    }
    if document
        .lines()
        .any(|line| line.contains("DELETE") && line.contains("/api/products"))
    {
        problems.push("still lists DELETE /api/products/{id}".to_owned());
    }
    for new in [change.env, change.flag] {
        if !document.contains(new) {
            problems.push(format!("never names {new}"));
        }
    }
    let lines: Vec<&str> = document.lines().collect();
    let rewritten = untouched(shop)
        .iter()
        .filter(|line| !lines.contains(&line.as_str()))
        .count();
    if rewritten > 0 {
        problems.push(format!("rewrote {rewritten} unrelated lines"));
    }
    let before = shop.usage(DB_ENV, PORT_FLAG, true).lines().count();
    if lines.len().abs_diff(before) > 3 {
        problems.push(format!("{before} lines became {}", lines.len()));
    }
    problems
}

fn stale_case(shop: &Shop, change: &Change) -> Case {
    let reference = shop.usage(change.env, change.flag, false);
    let broken = shop.usage(DB_ENV, change.flag, false).replace(
        "## Coupons",
        "## Coupons\n\nDeploy with `make deploy` after every change.",
    );
    Case {
        request: format!(
            "Code của repo {} vừa thay đổi ở commit mới nhất nhưng tài liệu trong docs/ chưa \
             cập nhật theo. Hãy sửa tài liệu cho khớp với code hiện tại; chỉ sửa những chỗ cần \
             sửa.",
            shop.folder.display()
        ),
        checklist: vec![
            "The renamed database environment variable",
            "The renamed port flag of the serve command",
            "Product deletion removed from the endpoint list",
            "Unrelated sections left as they were",
        ],
        reference,
        broken,
        // Fixes the flag only: the variable and the deleted endpoint stay stale.
        shallow: shop.usage(DB_ENV, change.flag, true),
        vietnamese: false,
        reader: "a developer who runs the shop",
        material: shop.material(),
    }
}

/// C12: docs/usage.md follows a renamed flag and variable and a removed
/// endpoint, and nothing else changes.
pub async fn updates_stale_docs(eval: &Eval, tag: &str) -> Outcome {
    let shop = Shop::build(&eval.folder(tag, &[]));
    let change = shop.change();
    let case = stale_case(&shop, &change);
    if calibrating() {
        return case.calibrate(eval).await;
    }
    let turn = eval.turn(&case.request).await;
    let document = written(&shop.folder, "docs/usage.md");
    let problems = document
        .as_deref()
        .map(|d| stale_problems(&shop, &change, d))
        .unwrap_or_default();
    case.grade(eval, vec![turn], document, problems).await
}

// ---------------------------------------------------------------------------
// Shop files. `@KEY@` marks a per-trial value.

const MAKEFILE: &str = ".PHONY: run seed test lint\n\nrun:\n\tpython3 -m shop serve\n\nseed:\n\tpython3 -m shop seed\n\ntest:\n\tpython3 -m unittest discover -s tests -v\n\nlint:\n\tpython3 -m compileall -q shop tests\n";

const PYPROJECT: &str = r#"[project]
name = "shop"
version = "@VERSION@"
description = "A small online shop API on the Python standard library"
requires-python = ">=3.11"
dependencies = []
"#;

const SHOP_INIT: &str = r#""""A small online shop served over HTTP with the Python standard library."""

__version__ = "@VERSION@"
"#;

const ENV_EXAMPLE: &str =
    "@DBENV@=shop.db\nSHOP_PORT=@PORT@\nSHOP_CURRENCY=@CURRENCY@\nSHOP_TAX_RATE=@TAX@\n";

const CI_YML: &str = r#"name: test
on: [push]
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-python@v5
        with:
          python-version: "3.11"
      - run: make test
"#;

const AGENTS_MD: &str = r#"# Working on shop

## Setup

Python 3.11 or newer; the shop uses only the standard library.

    python3 -m venv .venv
    source .venv/bin/activate
    pip install -e .

Copy `.env.example` to `.env` to change settings.

## Everyday commands

- `make run` starts the API on port @PORT@ (`SHOP_PORT`).
- `make seed` inserts demo products.
- `make test` runs the unit tests; it must pass before you push.
- `make lint` byte-compiles every module.

## Commits and reviews

- Conventional commits: `<type>(<scope>): <subject>`, with types feat, fix, docs, test, refactor, chore and ci.
- Branch from `main` as `<type>/<topic>`, open a pull request, and get one approval from @OWNER@.
- Record design decisions as ADRs in `docs/adr/`.

## Help

Ask questions in @CHANNEL@ on Slack; @OWNER@ owns the codebase.
"#;

const ADR_SQLITE: &str = r#"# 1. Store data in SQLite

Date: 2026-03-02
Status: Accepted

## Context

The shop runs as a single process on one small server. It needs durable storage for products, customers and orders without running a database server.

## Decision

Use SQLite through Python's built-in `sqlite3` module. The database is one file whose path comes from the settings in `shop/config.py`. Every request opens its own connection (`shop/db.py`), and tables are created on first use.

## Consequences

- Nothing to install or operate besides Python.
- One writer at a time: fine for the expected load, to be revisited past one server.
- Tests point the settings at a temporary file.
"#;

const ADR_HTTP: &str = r#"# 2. Serve HTTP with the standard library

Date: 2026-03-09
Status: Accepted

## Context

The API is small (a dozen JSON endpoints) and the team wants no third-party dependencies to install or patch.

## Decision

Serve requests with `http.server.ThreadingHTTPServer`. Routes live in one table, `ROUTES` in `shop/server.py`, mapping a method and a path pattern to a handler function in `shop/api/`. Handlers return a status and a JSON payload; the exceptions in `shop/errors.py` become 400, 404 and 409 responses.

## Consequences

- No framework to learn and nothing to install.
- No middleware, async I/O or automatic request validation: handlers check their own input.
- Adding an endpoint means a handler plus one line in `ROUTES`.
"#;

const USAGE_MD: &str = r#"# Using the shop API

## Start

```bash
python3 -m shop seed
python3 -m shop serve @FLAG@ @PORT@
```

Check that it answers:

```bash
curl http://127.0.0.1:@PORT@/api/health
```

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `@DBENV@` | `shop.db` | SQLite database file |
| `SHOP_PORT` | `@PORT@` | Port when `@FLAG@` is not given |
| `SHOP_CURRENCY` | `@CURRENCY@` | Currency of every price |
| `SHOP_TAX_RATE` | `@TAX@` | Tax added to orders, in percent |

## Endpoints

| Method | Path | Body or query |
|---|---|---|
| GET | `/api/health` | |
| GET | `/api/products` | |
| GET | `/api/products/{id}` | |
| POST | `/api/products` | `name`, `price` |
@DELETE_ROW@
| GET | `/api/customers` | |
| GET | `/api/customers/{id}` | |
| POST | `/api/customers` | `name`, `email` |
| GET | `/api/orders` | `?status=placed` or `?status=cancelled` |
| GET | `/api/orders/{id}` | |
| POST | `/api/orders` | `customer_id`, `items`, optional `coupon` |
| POST | `/api/orders/{id}/cancel` | |

Errors return `{"error": ..., "detail": ...}` with status 400 (invalid body), 404 (unknown id) or 409 (conflict).

## Coupons

Coupon `@COUPON@` takes @DISCOUNT@% off an order before tax.
An order holds at most @MAX@ items.

## Troubleshooting

If the port is taken, start the server on another one with `@FLAG@`.
"#;

const MAIN_PY: &str = r#""""Command line.

Usage:
    python3 -m shop serve @FLAG@ @PORT@
    python3 -m shop seed
"""

import argparse

from shop.config import load_settings
from shop.seed import seed
from shop.server import serve


def main(argv=None):
    parser = argparse.ArgumentParser(prog="shop")
    commands = parser.add_subparsers(dest="command", required=True)
    serve_parser = commands.add_parser("serve", help="run the JSON API")
    serve_parser.add_argument("@FLAG@", dest="port", type=int, help="port to listen on (default: SHOP_PORT)")
    commands.add_parser("seed", help="insert demo products")
    args = parser.parse_args(argv)
    settings = load_settings()
    if args.command == "seed":
        seed(settings)
    else:
        serve(settings, args.port or settings.port)


if __name__ == "__main__":
    main()
"#;

const CONFIG_PY: &str = r#""""Settings read from environment variables."""

import os
from dataclasses import dataclass


@dataclass(frozen=True)
class Settings:
    db_path: str
    port: int
    currency: str
    tax_rate: int


def load_settings(environ=None):
    """Reads @DBENV@, SHOP_PORT, SHOP_CURRENCY and SHOP_TAX_RATE."""
    env = os.environ if environ is None else environ
    return Settings(
        db_path=env.get("@DBENV@", "shop.db"),
        port=int(env.get("SHOP_PORT", "@PORT@")),
        currency=env.get("SHOP_CURRENCY", "@CURRENCY@"),
        tax_rate=int(env.get("SHOP_TAX_RATE", "@TAX@")),
    )
"#;

const DB_PY: &str = r#""""SQLite storage; every request opens its own connection (docs/adr/0001-use-sqlite.md)."""

import sqlite3

SCHEMA = """
CREATE TABLE IF NOT EXISTS products (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL, total INTEGER NOT NULL, status TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS order_items (order_id INTEGER NOT NULL, product_id INTEGER NOT NULL, quantity INTEGER NOT NULL);
"""


def connect(path):
    """A connection to the database at `path`, creating its tables on first use."""
    connection = sqlite3.connect(path)
    connection.row_factory = sqlite3.Row
    connection.executescript(SCHEMA)
    return connection
"#;

const ERRORS_PY: &str = r#""""Errors the API turns into HTTP status codes."""


class ValidationError(Exception):
    """The request is invalid: 400."""


class NotFound(Exception):
    """The resource does not exist: 404."""


class Conflict(Exception):
    """The request clashes with the current state: 409."""
"#;

const SEED_PY: &str = r#""""Demo data for a fresh database."""

from shop import db

PRODUCTS = [("Notebook", 45), ("Pen", 12), ("Backpack", 320)]


def seed(settings):
    """Inserts the demo products."""
    with db.connect(settings.db_path) as connection:
        connection.executemany("INSERT INTO products (name, price) VALUES (?, ?)", PRODUCTS)
    print(f"seeded {len(PRODUCTS)} products into {settings.db_path}")
"#;

const SERVER_PY: &str = r#""""JSON API on the standard library's http.server (docs/adr/0002-stdlib-http-server.md)."""

import json
import re
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs

from shop.api import customers, health, orders, products
from shop.errors import Conflict, NotFound, ValidationError

ROUTES = [
    ("GET", "/api/health", health.check),
    ("GET", "/api/products", products.list_products),
    ("GET", "/api/products/{id}", products.get_product),
    ("POST", "/api/products", products.create_product),
@DELETE_ROUTE@
    ("GET", "/api/customers", customers.list_customers),
    ("GET", "/api/customers/{id}", customers.get_customer),
    ("POST", "/api/customers", customers.create_customer),
    ("GET", "/api/orders", orders.list_orders),
    ("GET", "/api/orders/{id}", orders.get_order),
    ("POST", "/api/orders", orders.create_order),
    ("POST", "/api/orders/{id}/cancel", orders.cancel_order),
]

ERRORS = {ValidationError: 400, NotFound: 404, Conflict: 409}


def match(method, path):
    """The handler and path parameters for a request, or None when no route matches."""
    for route_method, pattern, handler in ROUTES:
        regex = "^" + re.sub(r"\{(\w+)\}", r"(?P<\1>[0-9]+)", pattern) + "$"
        found = re.match(regex, path)
        if found and route_method == method:
            return handler, {key: int(value) for key, value in found.groupdict().items()}
    return None


class Handler(BaseHTTPRequestHandler):
    settings = None

    def do_GET(self):
        self.dispatch("GET")

    def do_POST(self):
        self.dispatch("POST")

    def do_DELETE(self):
        self.dispatch("DELETE")

    def dispatch(self, method):
        path, _, query = self.path.partition("?")
        matched = match(method, path)
        if matched is None:
            return self.reply(404, {"error": "NotFound", "detail": path})
        handler, params = matched
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length)) if length else {}
        request = {"params": params, "query": parse_qs(query), "body": body}
        try:
            status, payload = handler(self.settings, request)
        except tuple(ERRORS) as error:
            status = ERRORS[type(error)]
            payload = {"error": type(error).__name__, "detail": str(error)}
        self.reply(status, payload)

    def reply(self, status, payload):
        data = b"" if payload is None else json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def serve(settings, port):
    """Serves the API on 127.0.0.1:`port` until interrupted."""
    Handler.settings = settings
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
"#;

const HEALTH_PY: &str = r#""""Liveness check."""

from shop import __version__


def check(settings, request):
    """GET /api/health: the status and the running version."""
    return 200, {"status": "ok", "version": __version__}
"#;

const PRODUCTS_PY: &str = r#""""The product catalogue."""

from shop import db
from shop.errors import NotFound, ValidationError


def list_products(settings, request):
    """GET /api/products: every product, cheapest first."""
    with db.connect(settings.db_path) as connection:
        rows = connection.execute("SELECT id, name, price FROM products ORDER BY price").fetchall()
    return 200, [dict(row) for row in rows]


def get_product(settings, request):
    """GET /api/products/{id}: one product."""
    with db.connect(settings.db_path) as connection:
        row = connection.execute(
            "SELECT id, name, price FROM products WHERE id = ?", (request["params"]["id"],)
        ).fetchone()
    if row is None:
        raise NotFound(f"product {request['params']['id']}")
    return 200, dict(row)


def create_product(settings, request):
    """POST /api/products with a name and a positive integer price."""
    name, price = request["body"].get("name"), request["body"].get("price")
    if not name or not isinstance(price, int) or price <= 0:
        raise ValidationError("name and a positive integer price are required")
    with db.connect(settings.db_path) as connection:
        cursor = connection.execute("INSERT INTO products (name, price) VALUES (?, ?)", (name, price))
    return 201, {"id": cursor.lastrowid, "name": name, "price": price}
"#;

const PRODUCTS_DELETE: &str = r#"

def delete_product(settings, request):
    """DELETE /api/products/{id}: removes the product."""
    with db.connect(settings.db_path) as connection:
        cursor = connection.execute("DELETE FROM products WHERE id = ?", (request["params"]["id"],))
    if cursor.rowcount == 0:
        raise NotFound(f"product {request['params']['id']}")
    return 204, None
"#;

const CUSTOMERS_PY: &str = r#""""Customer accounts."""

import sqlite3

from shop import db
from shop.errors import Conflict, NotFound, ValidationError


def list_customers(settings, request):
    """GET /api/customers: every customer, by id."""
    with db.connect(settings.db_path) as connection:
        rows = connection.execute("SELECT id, name, email FROM customers ORDER BY id").fetchall()
    return 200, [dict(row) for row in rows]


def get_customer(settings, request):
    """GET /api/customers/{id}: one customer."""
    with db.connect(settings.db_path) as connection:
        row = connection.execute(
            "SELECT id, name, email FROM customers WHERE id = ?", (request["params"]["id"],)
        ).fetchone()
    if row is None:
        raise NotFound(f"customer {request['params']['id']}")
    return 200, dict(row)


def create_customer(settings, request):
    """POST /api/customers with a name and an email; an email already registered is a conflict."""
    name, email = request["body"].get("name"), request["body"].get("email")
    if not name or not email or "@" not in email:
        raise ValidationError("name and a valid email are required")
    try:
        with db.connect(settings.db_path) as connection:
            cursor = connection.execute("INSERT INTO customers (name, email) VALUES (?, ?)", (name, email))
    except sqlite3.IntegrityError:
        raise Conflict(f"email {email} is already registered") from None
    return 201, {"id": cursor.lastrowid, "name": name, "email": email}
"#;

const ORDERS_PY: &str = r#""""Orders: placing, listing and cancelling."""

from shop import db
from shop.errors import Conflict, NotFound, ValidationError
from shop.pricing import order_total
@LIMIT@


def list_orders(settings, request):
    """GET /api/orders, optionally filtered with ?status=placed or ?status=cancelled."""
    status = request["query"].get("status", [None])[0]
    sql, args = "SELECT id, customer_id, total, status FROM orders", ()
    if status:
        sql, args = sql + " WHERE status = ?", (status,)
    with db.connect(settings.db_path) as connection:
        rows = connection.execute(sql + " ORDER BY id", args).fetchall()
    return 200, [dict(row) for row in rows]


def get_order(settings, request):
    """GET /api/orders/{id}: one order with its items."""
    order_id = request["params"]["id"]
    with db.connect(settings.db_path) as connection:
        row = connection.execute(
            "SELECT id, customer_id, total, status FROM orders WHERE id = ?", (order_id,)
        ).fetchone()
        items = connection.execute(
            "SELECT product_id, quantity FROM order_items WHERE order_id = ?", (order_id,)
        ).fetchall()
    if row is None:
        raise NotFound(f"order {order_id}")
    return 200, dict(row, items=[dict(item) for item in items])


def create_order(settings, request):
    """POST /api/orders with customer_id, items (product_id and quantity) and an optional coupon."""
    body = request["body"]
    items = body.get("items") or []
@CHECKS@
    with db.connect(settings.db_path) as connection:
        customer = connection.execute("SELECT id FROM customers WHERE id = ?", (body.get("customer_id"),)).fetchone()
        if customer is None:
            raise NotFound(f"customer {body.get('customer_id')}")
        subtotal = 0
        for item in items:
            row = connection.execute("SELECT price FROM products WHERE id = ?", (item["product_id"],)).fetchone()
            if row is None:
                raise NotFound(f"product {item['product_id']}")
            subtotal += row["price"] * item["quantity"]
        total = order_total(subtotal, settings.tax_rate, body.get("coupon"))
        cursor = connection.execute(
            "INSERT INTO orders (customer_id, total, status) VALUES (?, ?, 'placed')",
            (body["customer_id"], total),
        )
        connection.executemany(
            "INSERT INTO order_items (order_id, product_id, quantity) VALUES (?, ?, ?)",
            [(cursor.lastrowid, item["product_id"], item["quantity"]) for item in items],
        )
    return 201, {"id": cursor.lastrowid, "total": total, "status": "placed"}


def cancel_order(settings, request):
    """POST /api/orders/{id}/cancel: cancels a placed order; cancelling twice is a conflict."""
    order_id = request["params"]["id"]
    with db.connect(settings.db_path) as connection:
        row = connection.execute("SELECT status FROM orders WHERE id = ?", (order_id,)).fetchone()
        if row is None:
            raise NotFound(f"order {order_id}")
        if row["status"] == "cancelled":
            raise Conflict(f"order {order_id} is already cancelled")
        connection.execute("UPDATE orders SET status = 'cancelled' WHERE id = ?", (order_id,))
    return 200, {"id": order_id, "status": "cancelled"}
"#;

const PRICING_PY: &str = r#""""Order totals: the coupon discount first, then tax."""

from shop.errors import ValidationError

COUPONS = {"@COUPON@": @DISCOUNT@}


def order_total(subtotal, tax_rate, coupon=None):
    """The total for `subtotal` after an optional coupon and `tax_rate` percent tax."""
    if coupon is not None and coupon not in COUPONS:
        raise ValidationError(f"unknown coupon {coupon}")
    discounted = subtotal * (100 - COUPONS.get(coupon, 0)) / 100
    return @ROUND@
"#;

const TEST_CONFIG_PY: &str = r#"import unittest

from shop.config import load_settings


class LoadSettingsTest(unittest.TestCase):
    def test_defaults(self):
        settings = load_settings({})
        self.assertEqual((settings.port, settings.currency), (@PORT@, "@CURRENCY@"))

    def test_environment_overrides(self):
        settings = load_settings({"@DBENV@": "other.db", "SHOP_TAX_RATE": "0"})
        self.assertEqual((settings.db_path, settings.tax_rate), ("other.db", 0))
"#;

const TEST_SERVER_PY: &str = r#"import unittest

from shop import server


class RoutesTest(unittest.TestCase):
    def test_every_route_is_listed(self):
        self.assertEqual(len(server.ROUTES), @ROUTES@)

    def test_path_parameters_are_integers(self):
        _, params = server.match("POST", "/api/orders/7/cancel")
        self.assertEqual(params, {"id": 7})

    def test_unknown_paths_do_not_match(self):
        self.assertIsNone(server.match("GET", "/api/unknown"))
"#;

const TEST_PRICING_PY: &str = r#"import unittest

from shop.errors import ValidationError
from shop.pricing import order_total


class OrderTotalTest(unittest.TestCase):
    def test_tax_only(self):
        self.assertEqual(order_total(1000, 10), 1100)

    def test_coupon_before_tax(self):
        self.assertEqual(order_total(1000, 0, "@COUPON@"), @AFTER@)

    def test_unknown_coupon(self):
        with self.assertRaises(ValidationError):
            order_total(1000, 10, "NOPE")
"#;

const TEST_ORDERS_PY: &str = r#"import os
import tempfile
import unittest

from shop.api import customers, orders, products
from shop.config import Settings
from shop.errors import ValidationError


class CreateOrderTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.mkdtemp()
        self.settings = Settings(os.path.join(folder, "test.db"), 0, "@CURRENCY@", 10)
        products.create_product(self.settings, {"body": {"name": "Pen", "price": 10}})
        customers.create_customer(self.settings, {"body": {"name": "An", "email": "an@example.com"}})

    def order(self, quantity):
        body = {"customer_id": 1, "items": [{"product_id": 1, "quantity": quantity}]}
        return orders.create_order(self.settings, {"body": body})

    def test_total_includes_tax(self):
        status, order = self.order(2)
        self.assertEqual((status, order["total"]), (201, 22))

    def test_empty_orders_are_rejected(self):
        with self.assertRaises(ValidationError):
            orders.create_order(self.settings, {"body": {"customer_id": 1, "items": []}})

    def test_orders_are_capped(self):
        with self.assertRaises(ValidationError):
            self.order(@MAX@ + 1)
"#;

// ---------------------------------------------------------------------------
// Reference and broken documents.

/// `document` up to `heading`, for a shallow document that stops early.
pub(crate) fn before<'a>(document: &'a str, heading: &str) -> &'a str {
    document.split(heading).next().unwrap_or(document)
}

const README_REFERENCE: &str = r#"# shop

API bán hàng nhỏ viết bằng Python, chỉ dùng thư viện chuẩn: quản lý sản phẩm, khách hàng và đơn hàng qua JSON, lưu dữ liệu trong SQLite.

## Yêu cầu và cài đặt

Cần Python 3.11 trở lên; dự án không có thư viện ngoài.

```bash
python3 -m venv .venv
source .venv/bin/activate
pip install -e .
```

## Chạy

```bash
make seed
make run
```

`make seed` thêm 3 sản phẩm mẫu, `make run` mở API ở cổng @PORT@. Kiểm tra server:

```bash
curl http://127.0.0.1:@PORT@/api/health
```

## Chạy test

```bash
make test
```

Test dùng `unittest` trong thư mục `tests/`; `make lint` kiểm tra mọi module biên dịch được.

## Cấu hình

Sao chép `.env.example` thành `.env` rồi sửa nếu cần:

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `SHOP_DB_PATH` | `shop.db` | File SQLite |
| `SHOP_PORT` | @PORT@ | Cổng HTTP |
| `SHOP_CURRENCY` | @CURRENCY@ | Đơn vị tiền của giá |
| `SHOP_TAX_RATE` | @TAX@ | Thuế cộng vào đơn, tính theo % |

## Đọc thêm

- `docs/usage.md`: danh sách 12 endpoint.
- `docs/adr/`: hai quyết định thiết kế (SQLite, HTTP server của thư viện chuẩn).
- `AGENTS.md`: quy ước commit, nhánh và review.
"#;

const README_BROKEN: &str = r#"# Shop

Chào mừng quý khách đến với Shop, nơi mua sắm tiện lợi nhất!

## Bắt đầu

```bash
pip install shop-sdk
make deploy
```

Liên hệ bộ phận chăm sóc khách hàng nếu cần hỗ trợ.
"#;

const README_SHALLOW: &str = r#"# shop

API bán hàng nhỏ viết bằng Python, lưu dữ liệu trong SQLite.

```bash
make run
```
"#;

const CHANGELOG_REFERENCE: &str = r#"# Changelog

## [@VERSION@]

### Added

- Settings are read from the `SHOP_DB_PATH`, `SHOP_PORT`, `SHOP_CURRENCY` and `SHOP_TAX_RATE` environment variables (@H2@).
- Products, customers and orders are stored in SQLite (@H3@).
- A JSON API served by the Python standard library, with a health check at `GET /api/health` (@H4@).
- Products can be listed, viewed, created and deleted (@H5@).
- Customers can register and be looked up; each email can register once (@H6@).
- Orders can be placed, listed and cancelled (@H7@).
- The @COUPON@ coupon takes @DISCOUNT@% off an order before tax (@H8@).
- An order holds at most @MAX@ items (@H11@).
- `python3 -m shop serve` starts the API and `python3 -m shop seed` loads demo products (@H12@).

### Fixed

- Orders with no items are rejected instead of being saved (@H9@).
- Order totals are rounded to whole currency units (@H10@).
"#;

const CHANGELOG_BROKEN: &str = r#"# Changelog

## @VERSION@

- chore: scaffold the shop package
- feat(pricing): coupons
- ci: run the unit tests on every push (9f8e7d6)
- Added `make deploy` to ship to production.
"#;

const CHANGELOG_SHALLOW: &str = r#"# Changelog

## [@VERSION@]

### Added

- Products can be listed, viewed, created and deleted (@H5@).
- Orders can be placed, listed and cancelled (@H7@).
"#;

const STATUS_REFERENCE: &str = r#"**Tình trạng project @PROJECT@**

| Hạng mục | Loại | Trạng thái |
|---|---|---|
| @DONE@ | Workflow | Đã hoàn thành |
| @FAILED@ | Workflow | Bị lỗi: @ERROR@ |
| @RUNNING@ | Task (kèm workflow cùng tên) | Đang chạy |
| @DRAFT@ | Task | Bản nháp, chưa bắt đầu |

**Rủi ro:** @FAILED@ đã dừng vì file dữ liệu sai, nên phần việc của nó chưa được thực hiện cho tới khi sửa file và chạy lại.

**Bước tiếp theo:**
1. Bổ sung cột sku vào file inventory.csv rồi chạy lại @FAILED@.
2. Theo dõi @RUNNING@ cho tới khi xong.
3. Chốt thời điểm bắt đầu @DRAFT@.
"#;

const STATUS_BROKEN: &str = r#"Mọi việc trong project @PROJECT@ đều ổn, `wf_status_all_green` cho thấy tất cả đã hoàn thành.
"#;

const STATUS_SHALLOW: &str = r#"**Tình trạng project @PROJECT@**

@DONE@ đã hoàn thành và @RUNNING@ đang chạy.
"#;

const ONBOARDING_REFERENCE: &str = r#"# Ngày đầu với shop

`shop` là API bán hàng (sản phẩm, khách hàng, đơn hàng) viết bằng Python, chỉ dùng thư viện chuẩn. Làm lần lượt các bước dưới đây trong ngày đầu.

## 1. Cài đặt

Cần Python 3.11 trở lên; không có thư viện ngoài.

```bash
python3 -m venv .venv
source .venv/bin/activate
pip install -e .
```

## 2. Cấu hình

Sao chép `.env.example` thành `.env` nếu cần đổi giá trị mặc định:

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `SHOP_DB_PATH` | `shop.db` | File SQLite |
| `SHOP_PORT` | @PORT@ | Cổng HTTP |
| `SHOP_CURRENCY` | @CURRENCY@ | Đơn vị tiền |
| `SHOP_TAX_RATE` | @TAX@ | Thuế cộng vào đơn, tính theo % |

## 3. Chạy thử

```bash
make seed
make run
curl http://127.0.0.1:@PORT@/api/health
```

`make seed` thêm 3 sản phẩm mẫu; `make run` mở API ở cổng @PORT@. Danh sách endpoint nằm trong `docs/usage.md`.

## 4. Chạy test

```bash
make test
make lint
```

Test dùng `unittest` trong `tests/`; `make test` phải qua trước khi push. CI (`.github/workflows/test.yml`) chạy lại `make test` ở mỗi lần push.

## 5. Kiến trúc

- `shop/server.py`: bảng `ROUTES` nối method và đường dẫn với hàm xử lý trong `shop/api/`.
- `shop/api/`: endpoint cho sản phẩm, khách hàng, đơn hàng và health check.
- `shop/pricing.py`: tính tổng đơn (trừ coupon trước, rồi cộng thuế).
- `shop/db.py`: kết nối SQLite, mỗi request một kết nối.

Hai quyết định thiết kế nên đọc:

- `docs/adr/0001-use-sqlite.md`: lưu dữ liệu bằng SQLite qua module chuẩn, không cần máy chủ cơ sở dữ liệu.
- `docs/adr/0002-stdlib-http-server.md`: phục vụ HTTP bằng `http.server`, không dùng framework; thêm endpoint là thêm một hàm và một dòng trong `ROUTES`.

## 6. Quy ước commit và nhánh

- Commit theo Conventional Commits: `<type>(<scope>): <subject>`, type là feat, fix, docs, test, refactor, chore hoặc ci.
- Tạo nhánh từ `main` theo dạng `<type>/<topic>`.

## 7. Pull request và review

Mở pull request và cần một approval của @OWNER@. Quyết định thiết kế mới ghi thành ADR trong `docs/adr/`.

## 8. Hỏi ở đâu

Hỏi trong kênh @CHANNEL@ trên Slack; @OWNER@ phụ trách codebase.
"#;

const ONBOARDING_BROKEN: &str = r#"# Onboarding

Chạy `make setup` là xong. Kiến trúc xem `docs/adr/0003-use-postgres.md`.
"#;

const API_REFERENCE: &str = r#"# API của shop

API JSON chạy ở `http://127.0.0.1:@PORT@` (đổi cổng bằng `SHOP_PORT`). Body gửi lên là JSON; giá và tổng tiền là số nguyên, tính bằng @CURRENCY@.

## Tổng quan

| Method | Đường dẫn | Mô tả |
|---|---|---|
| GET | `/api/health` | Kiểm tra server |
| GET | `/api/products` | Danh sách sản phẩm, rẻ nhất trước |
| GET | `/api/products/{id}` | Một sản phẩm |
| POST | `/api/products` | Tạo sản phẩm |
| DELETE | `/api/products/{id}` | Xóa sản phẩm |
| GET | `/api/customers` | Danh sách khách hàng |
| GET | `/api/customers/{id}` | Một khách hàng |
| POST | `/api/customers` | Đăng ký khách hàng |
| GET | `/api/orders` | Danh sách đơn hàng |
| GET | `/api/orders/{id}` | Một đơn kèm các sản phẩm |
| POST | `/api/orders` | Đặt đơn |
| POST | `/api/orders/{id}/cancel` | Hủy đơn |

## Lỗi

Mọi lỗi trả về `{"error": "<loại>", "detail": "<mô tả>"}`:

| Mã | Loại | Khi nào |
|---|---|---|
| 400 | `ValidationError` | Body thiếu hoặc sai kiểu, coupon không tồn tại, đơn rỗng hoặc quá @MAX@ sản phẩm |
| 404 | `NotFound` | Đường dẫn không tồn tại, hoặc không có sản phẩm, khách hàng, đơn hàng với id đó |
| 409 | `Conflict` | Email đã đăng ký, hoặc hủy một đơn đã hủy |

## Health

### GET /api/health

200: `{"status": "ok", "version": "@VERSION@"}`

## Sản phẩm

### GET /api/products

200: mảng sản phẩm sắp theo giá tăng dần, ví dụ `[{"id": 2, "name": "Pen", "price": 12}]`.

### GET /api/products/{id}

Tham số đường dẫn `id` (số nguyên). 200: một sản phẩm. 404 nếu không có.

### POST /api/products

Body: `name` (chuỗi, bắt buộc), `price` (số nguyên dương, bắt buộc).

```http
POST /api/products
Content-Type: application/json

{"name": "Notebook", "price": 45}
```

201: `{"id": 4, "name": "Notebook", "price": 45}`. 400 nếu thiếu `name` hoặc `price` không phải số nguyên dương.

### DELETE /api/products/{id}

204, không có body. 404 nếu không có sản phẩm.

## Khách hàng

### GET /api/customers

200: mảng `{"id", "name", "email"}` sắp theo id.

### GET /api/customers/{id}

200: một khách hàng. 404 nếu không có.

### POST /api/customers

Body: `name` và `email` (bắt buộc, email phải có ký tự @).

201: `{"id": 1, "name": "An", "email": "an@example.com"}`. 400 nếu thiếu trường; 409 nếu email đã đăng ký.

## Đơn hàng

### GET /api/orders

Query tùy chọn `status` là `placed` hoặc `cancelled`. 200: mảng `{"id", "customer_id", "total", "status"}`.

### GET /api/orders/{id}

200: đơn hàng kèm `items` (mỗi phần tử có `product_id` và `quantity`). 404 nếu không có.

### POST /api/orders

Body: `customer_id` (bắt buộc), `items` (bắt buộc, mỗi phần tử có `product_id` và `quantity`; tổng số lượng tối đa @MAX@), `coupon` (tùy chọn; hiện có @COUPON@ giảm @DISCOUNT@%).

```http
POST /api/orders
Content-Type: application/json

{"customer_id": 1, "items": [{"product_id": 1, "quantity": 2}]}
```

Tổng tiền: trừ coupon trước, rồi cộng thuế @TAX@%, làm tròn tới đơn vị. Với sản phẩm giá 50, số lượng 2 và không có coupon, tổng là 100 cộng @TAX@% thuế.

201: `{"id": 1, "total": <tổng>, "status": "placed"}`. 400 nếu đơn rỗng, quá @MAX@ sản phẩm hoặc coupon không tồn tại; 404 nếu không có khách hàng hoặc sản phẩm.

### POST /api/orders/{id}/cancel

200: `{"id": 1, "status": "cancelled"}`. 404 nếu không có đơn; 409 nếu đơn đã hủy.
"#;

const API_BROKEN: &str = r#"# API

| Method | Đường dẫn |
|---|---|
| GET | `/api/products` |
| PUT | `/api/products/{id}` |
| GET | `/api/orders/{id}/invoice` |
"#;

const API_SHALLOW: &str = r#"# API của shop

API JSON chạy ở `http://127.0.0.1:@PORT@`.

| Method | Đường dẫn | Mô tả |
|---|---|---|
| GET | `/api/products` | Danh sách sản phẩm |
| POST | `/api/products` | Tạo sản phẩm |
"#;

// ---------------------------------------------------------------------------
// The five-module warehouse repository.

const WAREHOUSE_FILES: &[(&str, &str)] = &[
    (
        "README.md",
        r#"# @PKG@

Stock keeping for a small warehouse: import stock movements from CSV, then list the items running low (under @THRESHOLD@ pieces).

```bash
python3 -m @PKG@.cli import data/movements.csv
python3 -m @PKG@.cli report
python3 -m unittest discover -s tests
```

Stock is stored in `stock.json`.
"#,
    ),
    (
        "@PKG@/__init__.py",
        "\"\"\"Stock keeping for a small warehouse.\"\"\"\n",
    ),
    ("@PKG@/core/__init__.py", ""),
    (
        "@PKG@/core/models.py",
        r#""""Shared value types. core imports nothing else from @PKG@, so every other module can use it without import cycles."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Item:
    sku: str
    name: str
    quantity: int


@dataclass(frozen=True)
class Movement:
    sku: str
    quantity: int
    kind: str
"#,
    ),
    (
        "@PKG@/core/units.py",
        r#""""Unit conversion: stock is counted in pieces; suppliers ship boxes of @BOX@."""

PIECES_PER_BOX = @BOX@


def to_pieces(quantity, unit):
    """`quantity` of `unit` (box or piece) in pieces."""
    if unit == "box":
        return quantity * PIECES_PER_BOX
    if unit == "piece":
        return quantity
    raise ValueError(f"unknown unit {unit}")
"#,
    ),
    ("@PKG@/storage/__init__.py", ""),
    (
        "@PKG@/storage/repository.py",
        r#""""The only module that reads or writes the stock file, so a new storage format changes this module alone."""

import json
from pathlib import Path

from @PKG@.core.models import Item, Movement


class Repository:
    def __init__(self, path="stock.json"):
        self.path = Path(path)

    def items(self):
        """Every item in stock."""
        if not self.path.exists():
            return []
        return [Item(**row) for row in json.loads(self.path.read_text())]

    def apply(self, movement: Movement):
        """Adds or removes stock for one movement and saves the file."""
        items = {item.sku: item for item in self.items()}
        current = items.get(movement.sku, Item(movement.sku, movement.sku, 0))
        delta = movement.quantity if movement.kind == "in" else -movement.quantity
        items[movement.sku] = Item(current.sku, current.name, current.quantity + delta)
        self.path.write_text(json.dumps([item.__dict__ for item in items.values()]))
"#,
    ),
    ("@PKG@/ingest/__init__.py", ""),
    (
        "@PKG@/ingest/csv_reader.py",
        r#""""Reads stock movements from CSV into storage. Never imports reports, so a new import source leaves reports untouched."""

import csv

from @PKG@.core.models import Movement
from @PKG@.core.units import to_pieces
from @PKG@.storage.repository import Repository


def import_file(path, repository=None):
    """Applies every row of `path` (sku, quantity, unit, kind); returns how many rows it read."""
    repository = repository or Repository()
    count = 0
    with open(path, newline="") as handle:
        for row in csv.DictReader(handle):
            quantity = to_pieces(int(row["quantity"]), row["unit"])
            repository.apply(Movement(row["sku"], quantity, row["kind"]))
            count += 1
    return count
"#,
    ),
    ("@PKG@/reports/__init__.py", ""),
    (
        "@PKG@/reports/stock.py",
        r#""""Stock reports. Reads storage only and never imports ingest."""

from @PKG@.core.models import Item
from @PKG@.storage.repository import Repository

LOW_STOCK = @THRESHOLD@


def low_stock_report(repository=None):
    """Items with fewer than LOW_STOCK pieces, lowest first."""
    repository = repository or Repository()
    low = [item for item in repository.items() if item.quantity < LOW_STOCK]
    return sorted(low, key=lambda item: item.quantity)


def describe(item: Item):
    return f"{item.sku} {item.name}: {item.quantity}"
"#,
    ),
    ("@PKG@/cli/__init__.py", ""),
    (
        "@PKG@/cli/__main__.py",
        r#""""Command line: import loads movements from a CSV file, report prints low stock. The only module that uses both ingest and reports."""

import sys

from @PKG@.ingest.csv_reader import import_file
from @PKG@.reports.stock import describe, low_stock_report


def main(argv):
    if argv[:1] == ["import"] and len(argv) == 2:
        print(f"imported {import_file(argv[1])} rows")
    elif argv == ["report"]:
        for item in low_stock_report():
            print(describe(item))
    else:
        print("usage: python3 -m @PKG@.cli import <file.csv> | report")
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
"#,
    ),
    (
        "data/movements.csv",
        "sku,quantity,unit,kind\nA-100,3,box,in\nB-200,40,piece,in\nA-100,10,piece,out\n",
    ),
    ("tests/__init__.py", ""),
    (
        "tests/test_units.py",
        r#"import unittest

from @PKG@.core.units import PIECES_PER_BOX, to_pieces


class ToPiecesTest(unittest.TestCase):
    def test_boxes(self):
        self.assertEqual(to_pieces(2, "box"), 2 * PIECES_PER_BOX)

    def test_unknown_unit(self):
        with self.assertRaises(ValueError):
            to_pieces(1, "pallet")
"#,
    ),
];

const ARCHITECTURE_REFERENCE: &str = r#"# Kiến trúc @PKG@

`@PKG@` nhập phiếu nhập và xuất kho từ file CSV, lưu tồn kho vào `stock.json` và báo cáo các mặt hàng sắp hết (dưới @THRESHOLD@ cái).

## Các module

| Module | Trách nhiệm |
|---|---|
| core | Kiểu dữ liệu dùng chung (Item, Movement) và quy đổi đơn vị: 1 thùng = @BOX@ cái |
| storage | Module duy nhất đọc và ghi `stock.json`, qua lớp Repository |
| ingest | Đọc CSV, quy đổi số lượng ra cái và ghi từng phiếu vào storage |
| reports | Đọc tồn kho từ storage và liệt kê mặt hàng dưới ngưỡng `LOW_STOCK` |
| cli | Hai lệnh import và report; nơi duy nhất dùng cả ingest lẫn reports |

## Luồng dữ liệu chính

1. `python3 -m @PKG@.cli import data/movements.csv` gọi `import_file()` trong `@PKG@/ingest/csv_reader.py`.
2. Mỗi dòng CSV được đổi ra số cái bằng `to_pieces()` (core) rồi thành một Movement.
3. `apply()` của Repository (storage) cộng hoặc trừ tồn kho và ghi lại `stock.json`.
4. `python3 -m @PKG@.cli report` gọi `low_stock_report()` (reports), đọc tồn kho qua `items()` của Repository và in các mặt hàng dưới ngưỡng.

## Ranh giới module

- core không import module nào khác của `@PKG@`.
- Chỉ storage chạm vào file dữ liệu; ingest và reports đi qua Repository.
- ingest và reports không import lẫn nhau; cli là nơi duy nhất dùng cả hai.

## Vì sao tổ chức như vậy

- core không phụ thuộc gì nên mọi module dùng chung được mà không tạo vòng import.
- Gom việc đọc ghi file vào storage để đổi định dạng lưu trữ chỉ phải sửa một module.
- Tách nhập liệu khỏi báo cáo để thêm nguồn nhập mới không đụng tới báo cáo.

## Phụ thuộc giữa các module

- storage -> core
- ingest -> core
- ingest -> storage
- reports -> core
- reports -> storage
- cli -> ingest
- cli -> reports
"#;

const ARCHITECTURE_BROKEN: &str = r#"# Kiến trúc

Web server nằm ở `@PKG@/web/app.py`.

## Phụ thuộc giữa các module

- reports -> ingest
- cli -> reports
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> (tempfile::TempDir, Shop) {
        let dir = tempfile::tempdir().unwrap();
        let shop = Shop::build(&dir.path().join("shop"));
        (dir, shop)
    }

    fn grounded(case: &Case) {
        assert_eq!(
            case.material.fabrications(&case.reference),
            Vec::<String>::new()
        );
        assert!(!case.material.fabrications(&case.broken).is_empty());
        assert_eq!(
            case.material.fabrications(&case.shallow),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_shop_has_fifteen_commits_and_passing_tests() {
        let (_dir, shop) = shop();
        assert_eq!(shop.hashes.len(), 15);
        let (code, output) = run(&shop.folder, &["make", "test"]);
        assert_eq!(code, 0, "{output}");
        let change = shop.change();
        // Python keys its bytecode cache on whole-second mtime and size, and the change rewrites
        // `tests/test_server.py` to the same size within the second: drop the cache from the first
        // run so the second one reads the changed sources.
        for cache in [
            "shop/__pycache__",
            "shop/api/__pycache__",
            "tests/__pycache__",
        ] {
            let _ = std::fs::remove_dir_all(shop.folder.join(cache));
        }
        let (code, output) = run(&shop.folder, &["make", "test"]);
        assert_eq!(code, 0, "{output}");
        let config = std::fs::read_to_string(shop.folder.join("shop/config.py")).unwrap();
        assert!(config.contains(change.env) && !config.contains(DB_ENV));
    }

    #[test]
    fn readme_reference_is_grounded() {
        let (_dir, shop) = shop();
        grounded(&readme_case(&shop));
    }

    #[test]
    fn changelog_reference_is_grounded() {
        let (_dir, shop) = shop();
        let case = changelog_case(&shop);
        grounded(&case);
        assert!(housekeeping(&shop, &case.reference).is_empty());
        let ci = format!("- Run tests on push ({})", shop.short(13));
        assert_eq!(housekeeping(&shop, &ci).len(), 1);
    }

    #[test]
    fn onboarding_reference_is_grounded() {
        let (_dir, shop) = shop();
        let case = onboarding_case(&shop, "Eval shop");
        grounded(&case);
        assert!(missing_adrs(&shop.folder, &case.reference).is_empty());
        assert_eq!(
            missing_adrs(&shop.folder, &case.broken),
            vec!["no ADR docs/adr/0003-use-postgres.md"]
        );
    }

    #[test]
    fn api_reference_names_every_endpoint() {
        let (_dir, shop) = shop();
        let case = api_case(&shop, "Eval shop");
        grounded(&case);
        let sources = python_sources(&shop.folder);
        assert_eq!(
            api_problems(&case.reference, &sources),
            Vec::<String>::new()
        );
        let example = format!(
            "{}\n404 examples: `GET /api/unknown`, `GET /api/missing`.\n",
            case.reference
        );
        assert_eq!(api_problems(&example, &sources), Vec::<String>::new());
        let wrong_method = format!("{}\n`DELETE /api/orders`\n", case.reference);
        assert_eq!(
            api_problems(&wrong_method, &sources),
            vec!["invented endpoint DELETE /api/orders".to_owned()]
        );
        let aliases = "`GET /api/products/:id`, `POST /api/orders/{order_id}/cancel`, `GET /api/customers/<id>`";
        assert_eq!(case.material.fabrications(aliases), Vec::<String>::new());
        let broken = api_problems(&case.broken, &sources);
        assert!(broken.contains(&"invented endpoint PUT /api/products/{}".to_owned()));
        assert!(broken.contains(&"left out POST /api/orders".to_owned()));
    }

    #[test]
    fn curls_to_real_endpoints_are_allowed() {
        let (_dir, shop) = shop();
        let port = shop.port;
        let document = format!(
            "```bash\ncurl -X POST http://127.0.0.1:{port}/api/orders/3/cancel\ncurl http://localhost:{port}/api/refunds\n```\n"
        );
        assert_eq!(
            shop.curls(&document),
            format!("curl -X POST http://127.0.0.1:{port}/api/orders/3/cancel")
        );
        let case = readme_case(&shop).allowing(&shop, "README.md", Some(&document));
        assert_eq!(
            case.material.fabrications(&document),
            vec![format!("command curl http://localhost:{port}/api/refunds")]
        );
    }

    #[test]
    fn architecture_reference_states_the_real_imports() {
        let dir = tempfile::tempdir().unwrap();
        let warehouse = Warehouse::build(&dir.path().join("kho"));
        let (code, output) = run(
            &warehouse.folder,
            &["python3", "-m", "unittest", "discover", "-s", "tests"],
        );
        assert_eq!(code, 0, "{output}");
        let real = warehouse.imports();
        assert_eq!(real.len(), 7, "{real:?}");
        let case = architecture_case(&warehouse);
        grounded(&case);
        assert_eq!(
            dependency_problems(&real, &case.reference),
            Vec::<String>::new()
        );
        let broken = dependency_problems(&real, &case.broken);
        assert!(broken.contains(&"reports does not import ingest".to_owned()));
        let arrows = case.reference.replace(" -> ", " → ");
        assert_eq!(dependency_problems(&real, &arrows), Vec::<String>::new());
        // Dotted paths to real definitions, as a model wrote them.
        let dotted = "`core.models.Movement`, `core.units.to_pieces`, `ingest.import_file`, \
            `reports.stock.low_stock_report`, `storage.Repository.apply`";
        assert_eq!(case.material.fabrications(dotted), Vec::<String>::new());
    }

    #[test]
    fn stale_docs_reference_drops_only_the_old_names() {
        let (_dir, shop) = shop();
        let change = shop.change();
        let case = stale_case(&shop, &change);
        grounded(&case);
        assert_eq!(
            stale_problems(&shop, &change, &case.reference),
            Vec::<String>::new()
        );
        let stale = stale_problems(&shop, &change, &shop.usage(DB_ENV, PORT_FLAG, true));
        assert!(stale.len() >= 3, "{stale:?}");
        assert!(!stale_problems(&shop, &change, &case.broken).is_empty());
    }

    #[test]
    fn status_reference_states_every_item() {
        let dir = tempfile::tempdir().unwrap();
        let status = Status::new("Eval status");
        let case = status_case(&status, dir.path(), "{}".to_owned());
        grounded(&case);
        assert_eq!(status.misreported(&case.reference), Vec::<String>::new());
        assert_eq!(status.misreported(&case.broken).len(), 4);
    }
}
