use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;
pub const DISCLAIMER: &str =
    "This shows what the code can do, not proof of what it will do. A clean report isn't a guarantee.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Notable,
    High,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Info => "INFO",
            Severity::Notable => "NOTABLE",
            Severity::High => "HIGH",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub tool_version: String,
    pub file: FileInfo,
    /// True when a limit stopped part of the scan. A partial report is not a clean one.
    pub partial: bool,
    pub plugins: Vec<PluginInfo>,
    pub libraries: Vec<Library>,
    pub nested: Vec<Nested>,
    pub obfuscation: Obfuscation,
    /// Which of the jar's own methods the plugin's entry points can reach. None when
    /// there's no plugin main class to start from (a mod, a library, a broken jar).
    pub reachability: Option<Reachability>,
    pub findings: Vec<Finding>,
    pub warnings: Vec<Warning>,
    pub stats: Stats,
    pub disclaimer: String,
}

impl Report {
    pub fn has_high(&self) -> bool {
        self.findings.iter().any(|f| f.severity == Severity::High)
    }

    /// The file couldn't be opened as a zip at all.
    pub fn is_unreadable(&self) -> bool {
        unreadable(&self.warnings)
    }
}

pub(crate) fn unreadable(warnings: &[Warning]) -> bool {
    warnings.iter().any(|w| w.code == "zip.unreadable" && w.location.is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginInfo {
    pub platform: String,
    pub descriptor: String,
    pub name: Option<String>,
    pub version: Option<String>,
    pub main: Option<String>,
    pub bootstrapper: Option<String>,
    pub loader: Option<String>,
    pub authors: Vec<String>,
    pub website: Option<String>,
    pub commands: Vec<String>,
    pub permissions: Vec<String>,
    /// Plugins this one needs to load, by name (Velocity: by id).
    pub dependencies: Vec<String>,
    /// Plugins it uses when they're installed.
    pub optional_dependencies: Vec<String>,
    pub folia_supported: bool,
    pub maven_libraries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Library {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Nested {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Obfuscation {
    pub score: u32,
    pub short_names: f64,
    pub default_package: f64,
    pub encoded_strings: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reachability {
    /// Classes the call graph starts from: the descriptor's main classes, then classes a
    /// service file or another resource names (sorted), then the manifest's. First 100.
    pub entry_points: Vec<String>,
    /// Methods in the top-level jar's classes, and how many of them are reachable.
    pub methods: u64,
    pub reached_methods: u64,
    /// Reachable code loads code at runtime (classes by computed names, class loaders,
    /// classes defined from bytes), so code marked unreached may still run.
    pub dynamic: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub rule: String,
    pub severity: Severity,
    pub title: String,
    pub why: String,
    pub legit_uses: String,
    /// Host, IP, webhook id, path, class name or hash for value-carrying rules.
    pub value: Option<String>,
    /// First 50 locations, sorted. When `path` leads to a later one, or there's no path and
    /// the first reached location is a later one, that one takes the 50th place.
    pub evidence: Vec<Evidence>,
    pub evidence_total: usize,
    /// True when the plugin's entry points can reach at least one location, false when
    /// every location is code they can't reach. None otherwise: no location is reached
    /// and some are outside the call graph (a resource, a nested jar, the jar as a
    /// whole), or there's no reachability for this jar.
    pub reached: Option<bool>,
    /// When `reached` is true: one call path from an entry point to the first reached
    /// location that has one, entry point first. Empty otherwise, and when the only
    /// reached code is a class whose static fields are used but none of whose methods
    /// run.
    pub path: Vec<Step>,
}

/// One method on a call path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    /// Class internal name.
    pub location: String,
    /// Method name and descriptor.
    pub method: String,
    /// How the step before it leads here.
    pub via: Via,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Via {
    /// The server starts the plugin here: its main class, or a class it declares.
    Entry,
    /// A direct call, or a call through an interface or superclass.
    Call,
    /// The server, a library or the JVM calls it on an object the step before creates:
    /// an event handler, a command executor, `run()`, `toString()`.
    Callback,
    /// Using a class runs its static initializer.
    StaticInit,
    /// The step before names the class for reflection, or lists its methods.
    Reflection,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Evidence {
    /// Class internal name or entry path, with nested jars as `lib.jar!/a/b/C`.
    pub location: String,
    /// Method name and descriptor, when the evidence is inside a method.
    pub method: Option<String>,
    pub detail: String,
    /// Whether the plugin's entry points reach this code. None when it doesn't apply, as
    /// for the finding's `reached`.
    pub reached: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub code: String,
    pub location: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub entries: u64,
    pub classes: u64,
    pub uncompressed_bytes: u64,
}
