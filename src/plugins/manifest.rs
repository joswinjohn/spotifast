//! `spotifast-plugin.json`: what a plugin is, what it may do and what it
//! lets the listener choose.

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const FILE: &str = "spotifast-plugin.json";
/// The version of the plugin interface this copy speaks.
pub const API: u32 = 1;
/// All of a plugin's scripts together.
const MAX_SOURCE: u64 = 4 << 20;
const MAX_MANIFEST: u64 = 256 << 10;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub api: u32,
    /// Run in this order, in one shared scope.
    pub scripts: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub surfaces: Vec<Surface>,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// Hosts it may talk to over HTTPS; `*.example.com` covers subdomains.
    pub network: Vec<String>,
    /// Pause, skip and seek.
    pub playback: bool,
    /// The playing track's lyrics.
    pub lyrics: bool,
    /// The spectrum of what is playing.
    pub audio: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    /// In place of the lyrics panel and full screen lyrics.
    Lyrics,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Setting {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    Toggle {
        default: bool,
    },
    Select {
        default: String,
        /// Each a value and the name shown for it.
        options: Vec<(String, String)>,
    },
    Range {
        default: f64,
        min: f64,
        max: f64,
    },
    /// Holds nothing: a press reaches the plugin as an `action` event.
    Button,
}

impl Setting {
    pub fn default(&self) -> serde_json::Value {
        match &self.kind {
            Kind::Toggle { default } => (*default).into(),
            Kind::Select { default, .. } => default.as_str().into(),
            Kind::Range { default, .. } => (*default).into(),
            Kind::Button => serde_json::Value::Null,
        }
    }

    /// Whether `value` is one this setting can hold.
    pub fn accepts(&self, value: &serde_json::Value) -> bool {
        match &self.kind {
            Kind::Toggle { .. } => value.is_boolean(),
            Kind::Select { options, .. } => value
                .as_str()
                .is_some_and(|value| options.iter().any(|(option, _)| option == value)),
            Kind::Range { min, max, .. } => value
                .as_f64()
                .is_some_and(|value| (*min..=*max).contains(&value)),
            Kind::Button => false,
        }
    }
}

impl Permissions {
    /// Names exactly these permissions, so that a plugin asking for more
    /// after an update is asked about again.
    pub fn fingerprint(&self) -> String {
        let mut hosts = self.network.clone();
        hosts.sort();
        let text = format!("{hosts:?} {} {} {}", self.playback, self.lyrics, self.audio);
        Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Whether `url` is one the plugin may ask for.
    pub fn allows(&self, url: &reqwest::Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && self
                .network
                .iter()
                .any(|allowed| match allowed.strip_prefix("*.") {
                    Some(domain) => host
                        .strip_suffix(domain)
                        .is_some_and(|sub| sub.ends_with('.')),
                    None => host == allowed,
                })
    }
}

/// A host name and nothing else. An address is refused: nobody can tell from
/// one what they are agreeing to, and it could be a machine in the house.
fn valid_host(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    let labels: Vec<_> = name.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|top| top.bytes().any(|b| b.is_ascii_alphabetic()))
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|error| format!("{FILE}: {error}"))?;
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err("id must be lower-case letters, digits and hyphens".into());
        }
        if self.name.trim().is_empty() {
            return Err("name is empty".into());
        }
        if self.api != API {
            return Err(format!(
                "made for plugin interface {}, and this Spotifast has {API}",
                self.api
            ));
        }
        if self.scripts.is_empty() {
            return Err("scripts is empty".into());
        }
        if let Some(host) = self
            .permissions
            .network
            .iter()
            .find(|host| !valid_host(host))
        {
            return Err(format!("network: {host:?} is not a host name"));
        }
        let mut keys = std::collections::HashSet::new();
        for setting in &self.settings {
            if !keys.insert(&setting.key) {
                return Err(format!("setting {:?} is there twice", setting.key));
            }
            if let Kind::Range { min, max, .. } = setting.kind
                && !(min.is_finite() && max.is_finite() && min < max)
            {
                return Err(format!("setting {:?} has no range", setting.key));
            }
            if !matches!(setting.kind, Kind::Button) && !setting.accepts(&setting.default()) {
                return Err(format!("setting {:?} cannot hold its default", setting.key));
            }
        }
        Ok(())
    }

    /// Reads the plugin in `folder`.
    pub fn read(folder: &Path) -> Result<Self, String> {
        let path = folder.join(FILE);
        let size = std::fs::metadata(&path)
            .map_err(|error| format!("{FILE}: {error}"))?
            .len();
        if size > MAX_MANIFEST {
            return Err(format!("{FILE} is too large"));
        }
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{FILE}: {error}"))?;
        Self::parse(&text)
    }

    /// The scripts' names and texts, all from inside `folder`.
    pub fn sources(&self, folder: &Path) -> Result<Vec<(String, String)>, String> {
        let root = folder
            .canonicalize()
            .map_err(|error| format!("{}: {error}", folder.display()))?;
        let mut total = 0;
        self.scripts
            .iter()
            .map(|name| {
                let relative = PathBuf::from(name);
                let plain = relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)));
                let path = root
                    .join(&relative)
                    .canonicalize()
                    .map_err(|error| format!("{name}: {error}"))?;
                if !plain || !path.starts_with(&root) {
                    return Err(format!("{name} is outside the plugin's folder"));
                }
                total += std::fs::metadata(&path).map_or(0, |found| found.len());
                if total > MAX_SOURCE {
                    return Err("its scripts are too large".into());
                }
                let text =
                    std::fs::read_to_string(&path).map_err(|error| format!("{name}: {error}"))?;
                Ok((name.clone(), text))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(extra: &str) -> Result<Manifest, String> {
        Manifest::parse(&format!(
            r#"{{"id":"a-plugin","name":"A","version":"1","api":1,"scripts":["main.js"]{extra}}}"#
        ))
    }

    #[test]
    fn a_manifest_needs_little_and_asks_for_nothing_by_default() {
        let manifest = with("").unwrap();
        assert_eq!(manifest.permissions, Permissions::default());
        assert!(manifest.surfaces.is_empty());
    }

    #[test]
    fn unknown_permissions_and_other_interfaces_are_refused() {
        assert!(with(r#","permissions":{"files":true}"#).is_err());
        let newer = r#"{"id":"a","name":"A","version":"1","api":2,"scripts":["m.js"]}"#;
        assert!(Manifest::parse(newer).unwrap_err().contains("interface 2"));
        let id = r#"{"id":"../a","name":"A","version":"1","api":1,"scripts":["m.js"]}"#;
        assert!(Manifest::parse(id).is_err());
    }

    #[test]
    fn hosts_are_names_and_match_whole() {
        for host in [
            "*",
            "localhost",
            "127.0.0.1",
            "https://a.com",
            "a.com/x",
            "*.*",
        ] {
            let list = format!(r#","permissions":{{"network":["{host}"]}}"#);
            assert!(with(&list).is_err(), "{host}");
        }
        let permissions = with(r#","permissions":{"network":["a.com","*.b.org"]}"#)
            .unwrap()
            .permissions;
        let allows = |url: &str| permissions.allows(&url.parse().unwrap());
        assert!(allows("https://a.com/x?y"));
        assert!(allows("https://deep.sub.b.org/"));
        for url in [
            "http://a.com/",
            "https://a.com:8443/",
            "https://x@a.com/",
            "https://evil-a.com/",
            "https://a.com.evil.net/",
            "https://b.org/",
            "https://notb.org/",
        ] {
            assert!(!allows(url), "{url}");
        }
    }

    #[test]
    fn asking_for_more_changes_the_fingerprint_and_order_does_not() {
        let hosts = |list: &[&str]| Permissions {
            network: list.iter().map(|host| (*host).into()).collect(),
            ..Permissions::default()
        };
        assert_eq!(
            hosts(&["a.com", "b.com"]).fingerprint(),
            hosts(&["b.com", "a.com"]).fingerprint()
        );
        assert_ne!(
            hosts(&["a.com"]).fingerprint(),
            hosts(&["a.com", "b.com"]).fingerprint()
        );
    }

    #[test]
    fn a_setting_holds_only_what_it_offers() {
        let settings = with(
            r#","settings":[
                {"key":"s","title":"S","type":"select","default":"a","options":[["a","A"]]},
                {"key":"r","title":"R","type":"range","default":5,"min":0,"max":10}]"#,
        )
        .unwrap()
        .settings;
        assert!(settings[0].accepts(&"a".into()));
        assert!(!settings[0].accepts(&"b".into()));
        assert!(!settings[1].accepts(&11.into()));
        let bad =
            r#","settings":[{"key":"r","title":"R","type":"range","default":50,"min":0,"max":10}]"#;
        assert!(with(bad).is_err());
    }

    #[test]
    fn scripts_stay_inside_the_folder() {
        let root = std::env::temp_dir().join(format!("spotifast-manifest-{}", std::process::id()));
        let folder = root.join("plugin");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(root.join("secret.js"), "1").unwrap();
        std::fs::write(folder.join("main.js"), "2").unwrap();
        let mut manifest = with("").unwrap();
        assert_eq!(manifest.sources(&folder).unwrap()[0].1, "2");
        manifest.scripts = vec!["../secret.js".into()];
        assert!(manifest.sources(&folder).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
