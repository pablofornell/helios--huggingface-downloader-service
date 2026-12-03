//! Access to gated repositories: the form of the model card, the saved answers that fill
//! it in, and the request. A request is sent only by [`post_access`]. Answers are
//! never logged: the types that hold them have no `Debug`.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use axum::Json as Body;
use axum::extract::State;
use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use time::{Date, Month};

use crate::api::{ApiError, ApiJson, ApiQuery, AppState, ErrorCode};
use crate::db::RepoKind;
use crate::hub::{self, AccessInfo, FileAccess, GateMode, HubError};

const MAX_TEXT_LEN: usize = 500;
const MAX_CUSTOM: usize = 50;
const MAX_FIELDS: usize = 100;
/// More than there are countries.
const MAX_OPTIONS: usize = 500;

// ---- JSON that keeps the order of its keys ----

/// Any JSON value. The order of the form is the order of the card, and the maps of
/// `serde_json` sort their keys.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }

    /// A plain value as text: YAML reads `options: [1, yes]` as other types.
    fn scalar(&self) -> Option<String> {
        match self {
            Self::Text(t) | Self::Number(t) => Some(t.clone()),
            Self::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AnyJson;

        impl<'de> Visitor<'de> for AnyJson {
            type Value = Json;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Number(v.to_string()))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(Json::Number(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(Json::Number(v.to_string()))
            }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::Text(v.to_owned()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Json, A::Error> {
                let mut list = Vec::new();
                while let Some(v) = a.next_element()? {
                    list.push(v);
                }
                Ok(Json::List(list))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Json, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = a.next_entry()? {
                    entries.push(entry);
                }
                Ok(Json::Map(entries))
            }
        }

        deserializer.deserialize_any(AnyJson)
    }
}

// ---- form ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    DatePicker,
    Country,
    Select,
    Checkbox,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    label: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Field {
    name: String,
    kind: FieldType,
    options: Vec<Choice>,
}

/// The fields of a card; `None` when the form cannot be read.
fn parse_fields(card: &Json) -> Option<Vec<Field>> {
    let entries = match card.get("extra_gated_fields") {
        None | Some(Json::Null) => return Some(Vec::new()),
        Some(Json::List(list)) if list.is_empty() => return Some(Vec::new()),
        Some(Json::Map(entries)) => entries,
        Some(_) => return None,
    };
    if entries.len() > MAX_FIELDS {
        return None;
    }
    let mut seen = HashSet::new();
    let mut fields: Vec<Field> = Vec::new();
    for (name, shape) in entries {
        let kind = match shape {
            Json::Text(kind) => kind,
            shape => shape.get("type")?.text()?,
        };
        let kind = match kind {
            "ip_location" => continue,
            "date_picker" => FieldType::DatePicker,
            "country" => FieldType::Country,
            "select" => FieldType::Select,
            "checkbox" => FieldType::Checkbox,
            // A type that the Hub may add later: the user can still write something.
            _ => FieldType::Text,
        };
        let options = match kind {
            FieldType::Select => parse_options(shape.get("options")?)?,
            _ => Vec::new(),
        };
        if name.trim().is_empty() || !seen.insert(name) {
            return None;
        }
        fields.push(Field {
            name: name.clone(),
            kind,
            options,
        });
    }
    Some(fields)
}

/// One option or more, up to a limit, each one a text or `{"label":...,"value":...}`.
fn parse_options(raw: &Json) -> Option<Vec<Choice>> {
    let Json::List(list) = raw else { return None };
    if list.is_empty() || list.len() > MAX_OPTIONS {
        return None;
    }
    let choice = |option: &Json| match option {
        Json::Map(_) => {
            let value = option.get("value").and_then(Json::scalar);
            let label = option.get("label").and_then(Json::scalar);
            let value = value.or_else(|| label.clone())?;
            Some(Choice {
                label: label.unwrap_or_else(|| value.clone()),
                value,
            })
        }
        plain => plain.scalar().map(|value| Choice {
            label: value.clone(),
            value,
        }),
    };
    list.iter().map(choice).collect()
}

// ---- saved answers ----

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    first_name: String,
    last_name: String,
    email: String,
    date_of_birth: String,
    country: String,
    affiliation: String,
    job_title: String,
    website: String,
    intended_use: String,
    accept_terms: bool,
    custom: Vec<Custom>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    label: String,
    value: String,
}

impl Profile {
    /// Trims the texts and checks everything; the error is for the user.
    fn checked(mut self) -> Result<Self, String> {
        let texts = [
            ("first_name", &mut self.first_name),
            ("last_name", &mut self.last_name),
            ("email", &mut self.email),
            ("date_of_birth", &mut self.date_of_birth),
            ("country", &mut self.country),
            ("affiliation", &mut self.affiliation),
            ("job_title", &mut self.job_title),
            ("website", &mut self.website),
            ("intended_use", &mut self.intended_use),
        ];
        let custom = self.custom.iter_mut().flat_map(|c| {
            [
                ("a custom label", &mut c.label),
                ("a custom value", &mut c.value),
            ]
        });
        for (name, text) in texts.into_iter().chain(custom) {
            *text = text.trim().to_owned();
            if text.chars().count() > MAX_TEXT_LEN {
                return Err(format!(
                    "{name} must have at most {MAX_TEXT_LEN} characters."
                ));
            }
        }
        if !self.date_of_birth.is_empty() && !is_date(&self.date_of_birth) {
            return Err("date_of_birth must be a date like 1990-01-31.".to_owned());
        }
        self.country = self.country.to_ascii_uppercase();
        if !self.country.is_empty() && country_names(&self.country).is_none() {
            return Err("country must be a two-letter country code like ES.".to_owned());
        }
        if self.custom.len() > MAX_CUSTOM {
            return Err(format!("custom must have at most {MAX_CUSTOM} answers."));
        }
        let mut seen = HashSet::new();
        for c in &self.custom {
            let label = plain(&c.label);
            if label.is_empty() {
                return Err("A custom label must have a letter or a digit.".to_owned());
            }
            if !seen.insert(label) {
                return Err("Two custom labels are the same.".to_owned());
            }
        }
        Ok(self)
    }
}

/// `YYYY-MM-DD`, and a real day.
fn is_date(text: &str) -> bool {
    let shape = text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    let day = || {
        let month = Month::try_from(text[5..7].parse::<u8>().ok()?).ok()?;
        let day = text[8..].parse().ok()?;
        Date::from_calendar_date(text[..4].parse().ok()?, month, day).ok()
    };
    shape && day().is_some()
}

/// One country per line: the ISO 3166-1 alpha-2 code, the English name, and other
/// names, with tabs between them.
const COUNTRIES: &str = include_str!("countries.txt");

/// All names of a country, the usual one first.
fn country_names(code: &str) -> Option<impl Iterator<Item = &'static str>> {
    COUNTRIES.lines().find_map(|line| {
        let (c, names) = line.split_once('\t')?;
        (c == code).then(|| names.split('\t'))
    })
}

/// The code of a country from its code or one of its names.
fn country_code(text: &str) -> Option<&'static str> {
    let wanted = plain(text);
    COUNTRIES.lines().find_map(|line| {
        let found = !wanted.is_empty() && line.split('\t').any(|n| plain(n) == wanted);
        found.then(|| &line[..2])
    })
}

// ---- filling in ----

/// For comparisons without case, spaces and punctuation.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Topic {
    FirstName,
    LastName,
    FullName,
    Email,
    BirthDate,
    Country,
    Affiliation,
    JobTitle,
    Website,
    IntendedUse,
}

/// Words that do not change what a label asks for.
const FILLER: [&str; 10] = [
    "your", "my", "the", "a", "please", "enter", "provide", "specify", "what", "is",
];

/// Labels that are known as a whole.
const PHRASES: [(Topic, &[&str]); 4] = [
    (
        Topic::FirstName,
        &["first name", "firstname", "given name", "forename"],
    ),
    (
        Topic::LastName,
        &["last name", "lastname", "family name", "surname"],
    ),
    (
        Topic::FullName,
        &[
            "name",
            "full name",
            "fullname",
            "full legal name",
            "legal name",
            "real name",
            "first and last name",
            "first name and last name",
            "first last name",
            "name and surname",
        ],
    ),
    (
        Topic::IntendedUse,
        &["use case", "use cases", "reason for access"],
    ),
];

/// Labels with at least one of the first words, and no word outside both lists. A
/// label that asks for one thing more ("company email") matches nothing.
const TOPICS: [(Topic, &[&str], &[&str]); 7] = [
    (
        Topic::Email,
        &["email", "mail"],
        &["e", "address", "contact"],
    ),
    (
        Topic::BirthDate,
        &["birth", "birthdate", "birthday", "dob"],
        &["date", "of", "yyyy", "mm", "dd"],
    ),
    (
        Topic::Country,
        &["country"],
        &[
            "of",
            "residence",
            "region",
            "or",
            "name",
            "current",
            "in",
            "which",
            "you",
            "are",
            "do",
            "live",
            "located",
            "based",
        ],
    ),
    (
        Topic::Affiliation,
        &[
            "affiliation",
            "affiliations",
            "organization",
            "organisation",
            "company",
            "university",
            "institution",
            "institute",
            "employer",
        ],
        &["or", "and", "name", "of", "current", "school", "lab"],
    ),
    (
        Topic::JobTitle,
        &["job", "role", "position", "occupation", "profession"],
        &["title", "or", "and", "current", "professional"],
    ),
    (
        Topic::Website,
        &["website", "homepage"],
        &["personal", "url", "link", "address", "or"],
    ),
    (
        Topic::IntendedUse,
        &["intended", "intend", "purpose"],
        &[
            "use",
            "uses",
            "usage",
            "case",
            "cases",
            "of",
            "for",
            "to",
            "how",
            "do",
            "you",
            "this",
            "model",
            "access",
            "and",
            "describe",
            "briefly",
            "requesting",
        ],
    ),
];

fn topic(label: &str) -> Option<Topic> {
    let mut words = words(label);
    words.retain(|w| !FILLER.contains(&w.as_str()));
    let phrase = words.join(" ");
    let known = PHRASES
        .iter()
        .find(|(_, phrases)| phrases.contains(&phrase.as_str()))
        .map(|(topic, _)| *topic);
    known.or_else(|| {
        TOPICS
            .iter()
            .find(|(_, main, more)| {
                let has = |list: &[&str], w: &String| list.contains(&w.as_str());
                words.iter().any(|w| has(main, w))
                    && words.iter().all(|w| has(main, w) || has(more, w))
            })
            .map(|(topic, _, _)| *topic)
    })
}

/// A `country` field asks for a country whatever its label, but not always for the
/// one where the user lives.
const OTHER_COUNTRY: [&str; 6] = [
    "citizenship",
    "citizen",
    "nationality",
    "origin",
    "birth",
    "born",
];

const ACCEPT: &[&str] = &["agree", "accept", "acknowledge"];

/// What can be accepted.
const DOCUMENT: &[&str] = &[
    "term",
    "terms",
    "condition",
    "conditions",
    "license",
    "licenses",
    "licence",
    "licences",
    "agreement",
    "agreements",
    "policy",
    "policies",
];

/// Words that cannot turn an acceptance into anything else.
const HARMLESS: &[&str] = &[
    "i",
    "we",
    "you",
    "your",
    "our",
    "hereby",
    "fully",
    "will",
    "to",
    "the",
    "a",
    "an",
    "this",
    "these",
    "all",
    "its",
    "s",
    "of",
    "and",
    "or",
    "in",
    "with",
    "for",
    "by",
    "above",
    "below",
    "following",
    "set",
    "be",
    "bound",
    "abide",
    "comply",
    "complying",
    "clicking",
    "submit",
    "checking",
    "ticking",
    "box",
    "use",
    "using",
    "model",
    "models",
    "dataset",
    "datasets",
    "restrictions",
    "requirements",
];

/// Words that are never part of the name of a license.
const NOT_A_NAME: &[&str] = &[
    "no",
    "not",
    "non",
    "never",
    "none",
    "neither",
    "nor",
    "without",
    "except",
    "cannot",
    "don",
    "t",
    "reject",
    "refuse",
    "decline",
    "email",
    "emails",
    "e",
    "mail",
    "mails",
    "mailing",
    "marketing",
    "newsletter",
    "newsletters",
    "promotion",
    "promotional",
    "advertising",
    "subscription",
    "communication",
    "communications",
    "contact",
    "data",
    "information",
    "personal",
    "third",
    "party",
    "parties",
    "share",
    "shared",
    "sharing",
    "sell",
    "selling",
    "sold",
    "sale",
    "age",
    "adult",
    "18",
    "21",
];

/// Whether a checkbox only states that the user accepts terms.
///
/// The box is ticked for the user, so a word that is not known here means no. Only the
/// name of a document is free: words with a capital letter or a number, right before
/// the word for the document ("the Llama 3.1 Community License Agreement").
fn only_accepts_terms(label: &str) -> bool {
    let simple = |c: char| c.is_ascii() || matches!(c, '‘' | '’' | '“' | '”' | '–' | '—');
    if !label.chars().all(simple) {
        return false;
    }
    // The only sharing that is a duty of the license.
    let label = label.replace("sharing requirements", "requirements");
    let (mut accepts, mut document, mut name) = (false, false, false);
    for word in label.split(|c: char| !c.is_ascii_alphanumeric()).rev() {
        let lower = word.to_ascii_lowercase();
        let in_list = |list: &[&str]| list.contains(&lower.as_str());
        if word.is_empty() {
            continue;
        } else if in_list(DOCUMENT) {
            (document, name) = (true, true);
        } else if in_list(ACCEPT) {
            (accepts, name) = (true, false);
        } else if in_list(HARMLESS) {
            // "the Terms of Use", "the NVIDIA Model License", "Stability AI's Policy".
            name &= matches!(lower.as_str(), "s" | "use" | "model" | "dataset");
        } else if !name || in_list(NOT_A_NAME) || word.starts_with(|c: char| c.is_lowercase()) {
            return false;
        }
    }
    accepts && document
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    Checked(bool),
    Text(String),
}

fn fill(field: &Field, profile: &Profile) -> Answer {
    let label = plain(&field.name);
    let custom = profile
        .custom
        .iter()
        .find(|c| plain(&c.label) == label)
        .map(|c| c.value.as_str());
    if field.kind == FieldType::Checkbox {
        return Answer::Checked(match custom {
            Some(value) => matches!(plain(value).as_str(), "true" | "yes" | "1"),
            None => profile.accept_terms && only_accepts_terms(&field.name),
        });
    }
    let text = match custom {
        Some(value) => fit(field, value),
        None => built_in(field, profile),
    };
    Answer::Text(text.unwrap_or_default())
}

/// A value in the form that the field takes; `None` when it takes no such value.
fn fit(field: &Field, value: &str) -> Option<String> {
    match field.kind {
        FieldType::Select => choose(field, value),
        FieldType::DatePicker => is_date(value).then(|| value.to_owned()),
        FieldType::Country => country_code(value).map(str::to_owned),
        FieldType::Text | FieldType::Checkbox => Some(value.to_owned()),
    }
}

fn choose(field: &Field, value: &str) -> Option<String> {
    let wanted = plain(value);
    field
        .options
        .iter()
        .find(|o| !wanted.is_empty() && (plain(&o.value) == wanted || plain(&o.label) == wanted))
        .map(|o| o.value.clone())
}

fn built_in(field: &Field, profile: &Profile) -> Option<String> {
    let topic = if field.kind == FieldType::Country {
        let other = words(&field.name)
            .iter()
            .any(|w| OTHER_COUNTRY.contains(&w.as_str()));
        (!other).then_some(Topic::Country)?
    } else {
        topic(&field.name)?
    };
    let value = match topic {
        Topic::FirstName => profile.first_name.clone(),
        Topic::LastName => profile.last_name.clone(),
        Topic::FullName if profile.first_name.is_empty() || profile.last_name.is_empty() => {
            return None;
        }
        Topic::FullName => format!("{} {}", profile.first_name, profile.last_name),
        Topic::Email => profile.email.clone(),
        Topic::BirthDate => profile.date_of_birth.clone(),
        Topic::Country => {
            let mut names = country_names(&profile.country)?;
            return match field.kind {
                FieldType::Country => Some(profile.country.clone()),
                FieldType::Select => names
                    .find_map(|name| choose(field, name))
                    .or_else(|| choose(field, &profile.country)),
                FieldType::Text => names.next().map(str::to_owned),
                FieldType::DatePicker | FieldType::Checkbox => None,
            };
        }
        Topic::Affiliation => profile.affiliation.clone(),
        Topic::JobTitle => profile.job_title.clone(),
        Topic::Website => profile.website.clone(),
        Topic::IntendedUse => profile.intended_use.clone(),
    };
    // "Date of use" and the like: only the date of birth is a date.
    if field.kind == FieldType::DatePicker && topic != Topic::BirthDate {
        return None;
    }
    fit(field, &value)
}

// ---- the request ----

/// Every field has an answer that fits, and there is nothing else.
fn check_answers(fields: &[Field], answers: &BTreeMap<String, Answer>) -> Result<(), String> {
    // Not more, and below not less. The message does not quote the request.
    if answers.len() > fields.len() {
        return Err("There are answers for fields that the form does not have.".to_owned());
    }
    for f in fields {
        let name = &f.name;
        match (f.kind, answers.get(name)) {
            (_, None) => return Err(format!("{name:?} has no answer.")),
            (FieldType::Checkbox, Some(Answer::Checked(true))) => {}
            (FieldType::Checkbox, _) => return Err(format!("{name:?} must be checked.")),
            (_, Some(Answer::Checked(_))) => return Err(format!("{name:?} needs a text.")),
            (_, Some(Answer::Text(t))) if t.trim().is_empty() => {
                return Err(format!("{name:?} has no answer."));
            }
            (FieldType::Select, Some(Answer::Text(t)))
                if !f.options.iter().any(|o| o.value == *t) =>
            {
                return Err(format!("{name:?} does not have this option."));
            }
            (FieldType::DatePicker, Some(Answer::Text(t))) if !is_date(t) => {
                return Err(format!("{name:?} must be a date like 1990-01-31."));
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- routes ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Open,
    Granted,
    None,
    Pending,
    Rejected,
    NoToken,
    Unknown,
}

#[derive(Serialize)]
pub struct Access {
    kind: RepoKind,
    id: String,
    gated: Option<GateMode>,
    status: Status,
    heading: Option<String>,
    prompt: Option<String>,
    description: Option<String>,
    button: Option<String>,
    fields: Vec<FilledField>,
    page_url: String,
    form_id: String,
}

#[derive(Serialize)]
struct FilledField {
    name: String,
    #[serde(rename = "type")]
    kind: FieldType,
    options: Vec<Choice>,
    value: Answer,
}

/// A file that only users with access can read; weights if there are any. The Hub
/// shows `README.md` and `LICENSE` to everyone.
fn protected_file(files: &[String]) -> Option<&str> {
    const WEIGHTS: [&str; 7] = [
        ".safetensors",
        ".gguf",
        ".bin",
        ".pt",
        ".pth",
        ".ckpt",
        ".onnx",
    ];
    let hidden = |name: &&String| {
        let name = name.rsplit('/').next().unwrap_or(name).to_lowercase();
        let public = ["readme", "license", "licence", ".gitattributes"];
        !public.iter().any(|p| name.starts_with(p))
    };
    files
        .iter()
        .filter(hidden)
        .find(|name| WEIGHTS.iter().any(|end| name.ends_with(end)))
        .or_else(|| files.iter().find(hidden))
        .map(String::as_str)
}

/// The form is `None` when it cannot be read: then nobody can ask from here.
async fn status(state: &AppState, info: &AccessInfo, form: Option<&[Field]>) -> Status {
    if info.gated.is_none() {
        return Status::Open;
    }
    if state.hub.account().is_none() {
        return Status::NoToken;
    }
    let Some(file) = protected_file(&info.files) else {
        return Status::Unknown;
    };
    match state.hub.file_access(info.kind, &info.id, file).await {
        FileAccess::Granted => Status::Granted,
        FileAccess::NotAsked if form.is_none() => Status::Unknown,
        FileAccess::NotAsked => Status::None,
        FileAccess::Pending => Status::Pending,
        FileAccess::Rejected => Status::Rejected,
        FileAccess::Unknown => Status::Unknown,
    }
}

/// A text of the card that is shown with the form.
fn card_text<'a>(info: &'a AccessInfo, key: &str) -> Option<&'a str> {
    info.card.get(key).and_then(Json::text)
}

/// Stands for everything that the user sees before the request, but not for the
/// answers. As JSON, two different forms never give the same bytes.
fn form_id(info: &AccessInfo, form: Option<&[Field]>) -> String {
    let text = |key| card_text(info, key);
    let shown = serde_json::to_vec(&(
        info.kind,
        &info.id,
        info.gated,
        text("extra_gated_heading"),
        text("extra_gated_prompt"),
        text("extra_gated_description"),
        text("extra_gated_button_content"),
        form,
    ));
    hex::encode(Sha256::digest(
        shown.expect("texts and lists are always JSON"),
    ))
}

fn view(
    state: &AppState,
    info: AccessInfo,
    form: Option<Vec<Field>>,
    status: Status,
    profile: &Profile,
) -> Access {
    let text = |key| card_text(&info, key).map(str::to_owned);
    Access {
        form_id: form_id(&info, form.as_deref()),
        kind: info.kind,
        gated: info.gated,
        status,
        heading: text("extra_gated_heading"),
        prompt: text("extra_gated_prompt"),
        description: text("extra_gated_description"),
        button: text("extra_gated_button_content"),
        fields: form
            .unwrap_or_default()
            .into_iter()
            .map(|f| FilledField {
                value: fill(&f, profile),
                name: f.name,
                kind: f.kind,
                options: f.options,
            })
            .collect(),
        page_url: state.hub.page_url(info.kind, &info.id),
        id: info.id,
    }
}

async fn profile(state: &AppState) -> Result<Profile, ApiError> {
    let db = state.db.clone();
    let saved = state.queue.run(move |_| Ok(db.access_profile()?)).await?;
    Ok(saved
        .and_then(|json| {
            let parsed = serde_json::from_str(&json).ok();
            if parsed.is_none() {
                tracing::warn!("the saved access profile is not readable; it is ignored");
            }
            parsed
        })
        .unwrap_or_default())
}

pub async fn get_profile(State(state): State<AppState>) -> Result<Body<Profile>, ApiError> {
    Ok(Body(profile(&state).await?))
}

pub async fn put_profile(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<Profile>,
) -> Result<Body<Profile>, ApiError> {
    let profile = body
        .checked()
        .map_err(|message| ApiError::new(ErrorCode::InvalidRequest, message))?;
    let json = serde_json::to_string(&profile).map_err(ApiError::internal)?;
    let db = state.db.clone();
    state
        .queue
        .run(move |_| Ok(db.set_access_profile(&json)?))
        .await?;
    Ok(Body(profile))
}

#[derive(Deserialize)]
pub struct AccessQuery {
    kind: Option<RepoKind>,
    id: String,
}

pub async fn get_access(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<AccessQuery>,
) -> Result<Body<Access>, ApiError> {
    let kind = query.kind.unwrap_or_default();
    let info = state.hub.access_info(kind, &query.id).await?;
    let form = parse_fields(&info.card);
    let status = status(&state, &info, form.as_deref()).await;
    let profile = profile(&state).await?;
    Ok(Body(view(&state, info, form, status, &profile)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessBody {
    kind: Option<RepoKind>,
    id: String,
    form_id: String,
    answers: BTreeMap<String, Answer>,
}

pub async fn post_access(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<AccessBody>,
) -> Result<Body<Access>, ApiError> {
    let invalid = |message: String| ApiError::new(ErrorCode::InvalidRequest, message);
    let kind = body.kind.unwrap_or_default();
    hub::validate_id(kind, &body.id).map_err(|_| invalid("The id is not valid.".to_owned()))?;
    if state.hub.account().is_none() {
        return Err(HubError::Forbidden.into());
    }
    // Everything that can fail on our side comes before the request is sent.
    let profile = profile(&state).await?;
    let info = state.hub.access_info(kind, &body.id).await?;
    let form = parse_fields(&info.card);
    // The user agreed to what the page showed, not to what the author wrote since.
    if body.form_id != form_id(&info, form.as_deref()) {
        let message = "The author changed the terms or the form. Read them again.";
        return Err(ApiError::new(ErrorCode::FormChanged, message));
    }
    let Some(fields) = &form else {
        let message = "The form cannot be read. Ask on the page of the repository.";
        return Err(invalid(message.to_owned()));
    };
    check_answers(fields, &body.answers).map_err(invalid)?;
    let mut now = status(&state, &info, form.as_deref()).await;
    // After a lost answer the user sends the form again: the Hub gets it only once.
    if !matches!(now, Status::Open | Status::Granted | Status::Pending) {
        state.hub.ask_access(kind, &info.id, &body.answers).await?;
        now = status(&state, &info, form.as_deref()).await;
    }
    Ok(Body(view(&state, info, form, now, &profile)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> Json {
        serde_json::from_str(text).unwrap()
    }

    fn fields(text: &str) -> Option<Vec<Field>> {
        parse_fields(&json(&format!("{{\"extra_gated_fields\":{text}}}")))
    }

    fn field(name: &str, kind: FieldType) -> Field {
        Field {
            name: name.to_owned(),
            kind,
            options: Vec::new(),
        }
    }

    fn select(name: &str, options: &[(&str, &str)]) -> Field {
        Field {
            options: options
                .iter()
                .map(|(label, value)| Choice {
                    label: (*label).to_owned(),
                    value: (*value).to_owned(),
                })
                .collect(),
            ..field(name, FieldType::Select)
        }
    }

    fn custom(label: &str, value: &str) -> Custom {
        Custom {
            label: label.to_owned(),
            value: value.to_owned(),
        }
    }

    fn ada() -> Profile {
        Profile {
            first_name: "Ada".to_owned(),
            last_name: "Byron".to_owned(),
            email: "ada@example.org".to_owned(),
            date_of_birth: "1990-01-31".to_owned(),
            country: "GB".to_owned(),
            affiliation: "Engine Lab".to_owned(),
            job_title: "AI researcher".to_owned(),
            website: "https://example.org".to_owned(),
            intended_use: "Research".to_owned(),
            accept_terms: true,
            custom: Vec::new(),
        }
    }

    fn text(field: &Field, profile: &Profile) -> String {
        match fill(field, profile) {
            Answer::Text(t) => t,
            Answer::Checked(_) => panic!("{} is a checkbox", field.name),
        }
    }

    fn checked(name: &str, profile: &Profile) -> bool {
        match fill(&field(name, FieldType::Checkbox), profile) {
            Answer::Checked(b) => b,
            Answer::Text(_) => panic!("{name} is a text"),
        }
    }

    #[test]
    fn fields_keep_the_order_of_the_card() {
        let parsed = fields(
            r#"{"Z":"text","geo":"ip_location","Date of birth":"date_picker","A":"country",
                "Job":{"type":"select","options":["Student",{"label":"Other","value":"other"},
                {"label":"Only a label"},{"value":"v"},7,true]},
                "I accept":"checkbox","B":{"type":"text"},"New":"textarea"}"#,
        )
        .unwrap();
        let shape: Vec<_> = parsed.iter().map(|f| (f.name.as_str(), f.kind)).collect();
        assert_eq!(
            shape,
            [
                ("Z", FieldType::Text),
                ("Date of birth", FieldType::DatePicker),
                ("A", FieldType::Country),
                ("Job", FieldType::Select),
                ("I accept", FieldType::Checkbox),
                ("B", FieldType::Text),
                ("New", FieldType::Text),
            ]
        );
        let options: Vec<_> = parsed[3]
            .options
            .iter()
            .map(|o| (o.label.as_str(), o.value.as_str()))
            .collect();
        assert_eq!(
            options,
            [
                ("Student", "Student"),
                ("Other", "other"),
                ("Only a label", "Only a label"),
                ("v", "v"),
                ("7", "7"),
                ("true", "true"),
            ]
        );
    }

    #[test]
    fn cards_without_fields_and_with_bad_ones() {
        for none in ["null", "{}", "[]"] {
            assert_eq!(fields(none), Some(Vec::new()), "{none}");
        }
        for card in ["null", "{}", "[]", "7", "\"x\""] {
            assert_eq!(parse_fields(&json(card)), Some(Vec::new()), "{card}");
        }
        for bad in [
            "7",
            "true",
            "\"text\"",
            "[\"text\"]",
            r#"{"a":7}"#,
            r#"{"a":null}"#,
            r#"{"a":[]}"#,
            r#"{"a":{}}"#,
            r#"{"a":{"type":1}}"#,
            r#"{"a":"select"}"#,
            r#"{"a":{"type":"select"}}"#,
            r#"{"a":{"type":"select","options":[]}}"#,
            r#"{"a":{"type":"select","options":{"x":1}}}"#,
            r#"{"a":{"type":"select","options":[null]}}"#,
            r#"{"a":{"type":"select","options":[{}]}}"#,
            r#"{"a":"text","a":"text"}"#,
            r#"{" ":"text"}"#,
        ] {
            assert_eq!(fields(bad), None, "{bad}");
        }
    }

    #[test]
    fn labels_that_are_known() {
        for (want, labels) in [
            (
                Topic::FirstName,
                &["First Name", "first_name", "Your first name:", "Given name"][..],
            ),
            (Topic::LastName, &["Last Name", "Surname", "Family name"]),
            (
                Topic::FullName,
                &[
                    "Name",
                    "Full name",
                    "What is your name?",
                    "First and last name",
                ],
            ),
            (
                Topic::Email,
                &[
                    "Email",
                    "E-mail",
                    "Email address",
                    "Your e-mail address",
                    "Contact email",
                ],
            ),
            (
                Topic::BirthDate,
                &["Date of birth", "Birthday", "Date of birth (YYYY-MM-DD)"],
            ),
            (
                Topic::Country,
                &["Country", "Country of residence", "Country/Region"],
            ),
            (
                Topic::Affiliation,
                &[
                    "Affiliation",
                    "Company",
                    "Company/university",
                    "Organization or Affiliation",
                    "Affiliation (company/university)",
                    "Name of your institution",
                ],
            ),
            (
                Topic::JobTitle,
                &["Job title", "Role", "Current position", "Job Title / Role"],
            ),
            (Topic::Website, &["Website", "Personal website URL"]),
            (
                Topic::IntendedUse,
                &[
                    "Intended use",
                    "Purpose",
                    "Use case",
                    "How do you intend to use the model?",
                    "What is the purpose of access?",
                ],
            ),
        ] {
            for label in labels {
                assert_eq!(topic(label), Some(want), "{label}");
            }
        }
    }

    #[test]
    fn labels_that_ask_for_something_else_stay_empty() {
        for label in [
            "",
            "Company email",
            "Company website",
            "Email of your supervisor",
            "Organization type",
            "Company size",
            "Country of birth",
            "Country of citizenship",
            "Username",
            "Project name",
            "Name of the project",
            "Middle name",
            "Job function",
            "Phone",
            "Title",
            "Date",
            "I want to use this model for",
            "Receive email updates and promotions on Stability AI products, services, and research?",
            "How did you hear about us?",
            "Is this for commercial use",
        ] {
            assert_eq!(topic(label), None, "{label}");
            assert_eq!(text(&field(label, FieldType::Text), &ada()), "", "{label}");
        }
        let citizen = field("Country of citizenship", FieldType::Country);
        assert_eq!(text(&citizen, &ada()), "");
        // A known label on a field of another kind.
        assert_eq!(text(&field("Name", FieldType::DatePicker), &ada()), "");
        assert_eq!(text(&field("Purpose", FieldType::DatePicker), &ada()), "");
    }

    #[test]
    fn values_fit_the_type_of_the_field() {
        use FieldType::{Country, DatePicker, Text};
        let p = ada();
        assert_eq!(text(&field("Name", Text), &p), "Ada Byron");
        assert_eq!(text(&field("Date of birth", DatePicker), &p), "1990-01-31");
        assert_eq!(text(&field("Date of birth", Text), &p), "1990-01-31");
        assert_eq!(text(&field("Country", Country), &p), "GB");
        assert_eq!(text(&field("Where do you live?", Country), &p), "GB");
        assert_eq!(text(&field("Country", Text), &p), "United Kingdom");
        assert_eq!(text(&field("Affiliation", Text), &p), "Engine Lab");
        assert_eq!(text(&field("Website", Text), &p), "https://example.org");
        assert_eq!(text(&field("Intended use", Text), &p), "Research");
        // Half a name is no name.
        let mut half = ada();
        half.last_name.clear();
        assert_eq!(text(&field("Name", Text), &half), "");
        // An empty profile fills nothing.
        let empty = Profile::default();
        for f in [
            field("Name", Text),
            field("Country", Country),
            field("Country", Text),
            field("Date of birth", DatePicker),
            select("Job title", &[("Student", "s")]),
        ] {
            assert_eq!(text(&f, &empty), "", "{}", f.name);
        }
    }

    #[test]
    fn a_select_gets_one_of_its_options() {
        let p = ada();
        let job = select("Job title", &[("Student", "s"), ("AI Researcher", "air")]);
        assert_eq!(text(&job, &p), "air");
        let job = select("Job title", &[("Student", "s"), ("Other", "o")]);
        assert_eq!(text(&job, &p), "");
        for options in [
            &[("Spain", "ES"), ("United Kingdom", "x")][..],
            &[("Spain", "ES"), ("UK", "x")],
            &[("Spain", "ES"), ("Great Britain", "x")],
        ] {
            assert_eq!(text(&select("Country", options), &p), "x", "{options:?}");
        }
        assert_eq!(text(&select("Country", &[("GB", "GB")]), &p), "GB");
        assert_eq!(text(&select("Country", &[("Other", "o")]), &p), "");
        // Not a question about the country.
        assert_eq!(text(&select("Region", &[("UK", "x")]), &p), "");
        let news = select("Receive email updates?", &[("Yes", "Yes"), ("No", "No")]);
        assert_eq!(text(&news, &p), "");
    }

    #[test]
    fn custom_answers_win() {
        use FieldType::{Country, DatePicker, Text};
        let mut p = ada();
        p.custom = vec![
            custom("first name:", "Countess"),
            custom("I ACCEPT the terms!", "no"),
            custom("Newsletter", "Yes"),
            custom("Job title", "astronaut"),
            custom("Team", "red"),
            custom("Where", "spain"),
            custom("Start", "2026-01-02"),
            custom("End", "soon"),
            custom("Affiliation", ""),
        ];
        assert_eq!(text(&field("First Name", Text), &p), "Countess");
        assert!(!checked("I accept the terms", &p));
        assert!(checked("Newsletter", &p));
        // Not an option: empty, also when the built-in answer would be one.
        let job = select("Job title", &[("AI researcher", "a")]);
        assert_eq!(text(&job, &p), "");
        let team = select("TEAM", &[("Red", "r"), ("Blue", "b")]);
        assert_eq!(text(&team, &p), "r");
        assert_eq!(text(&field("Where", Country), &p), "ES");
        assert_eq!(text(&field("Start", DatePicker), &p), "2026-01-02");
        assert_eq!(text(&field("End", DatePicker), &p), "");
        assert_eq!(text(&field("Affiliation", Text), &p), "");
    }

    #[test]
    fn only_acceptance_is_ticked() {
        let p = ada();
        let mut strict = ada();
        strict.accept_terms = false;
        for label in [
            "I accept the terms",
            "Accept the license",
            "I agree to the terms and conditions.",
            "I AGREE TO THE TERMS",
            "I acknowledge the license",
            "You agree to comply with the above licence",
            "By clicking submit below, I agree to be bound by the Gemma Terms of Use",
            "I accept the Llama 3.1 Community License Agreement",
            "I agree to the terms of the OpenRAIL-M license",
            "I accept the above license agreement, and will use the Model complying with the set \
             of use restrictions and sharing requirements",
            "I agree to the License Agreement and acknowledge Stability AI's Privacy Policy",
            "I agree to the License Agreement and acknowledge Stability AI’s Privacy Policy",
        ] {
            assert!(checked(label, &p), "{label}");
            assert!(!checked(label, &strict), "{label}");
        }
        for label in [
            "",
            // No terms, or no acceptance.
            "I accept",
            "Terms",
            "I work for a company",
            "Commercial use",
            "I agree to share my contact information with the authors",
            "I agree not to use the model for military purposes",
            // Claims about the user.
            "I confirm that I am at least 18 years old",
            "I accept the terms and am at least 18 years old",
            "I accept the terms and confirm that I'm an adult",
            "I agree to the 18+ Terms",
            "I agree to the license and I AM OVER 18",
            "I confirm that I am affiliated with an accredited university",
            "I accept the terms on behalf of my university",
            "I confirm that I have read the license",
            "I accept the license as a researcher",
            // E-mail, marketing, and other uses of the data.
            "Subscribe to our newsletter",
            "I consent to receiving emails about new products",
            "I agree to receive marketing emails",
            "I agree to the terms and to receive emails",
            "I AGREE TO THE TERMS AND RECEIVE EMAILS",
            "I agree to the Email Policy",
            "I agree to the Marketing Terms",
            "I agree to the newsletter terms",
            "I accept to be contacted by the sales team",
            "I agree that you contact me",
            "I agree that my data may be sold to third parties",
            "I agree to the terms and that my data may be sold",
            "I agree to the Data Sharing Agreement",
            "I accept the terms and the sharing of the model with partners",
            "I accept the terms and the requirements of sharing",
            "By clicking Submit below I accept the terms of the license and acknowledge that the \
             information I provide will be collected stored processed and shared in accordance \
             with the Meta Privacy Policy",
            // Negations.
            "I do not accept the terms",
            "I don't agree to the terms",
            "I don’t agree to the terms",
            "I donʼt agree to the terms",
            "I do\u{200b}n\u{200b}ot agree to the terms",
            "I dont agree to the terms",
            "I DON'T AGREE TO THE TERMS",
            "I cannot accept the terms",
            "I can't accept the terms",
            "I won’t accept the license",
            "I accept no terms",
            "I ACCEPT NO TERMS",
            "I accept NONE of the Terms",
            "I never accept the terms",
            "I refuse to accept the terms",
            "I disagree to the terms and accept the policy",
            "I accept the terms without the license",
            // Not understood.
            "Я не accept the terms",
            "I accept the terms and pay a fee",
        ] {
            assert!(!checked(label, &p), "{label}");
        }
    }

    #[test]
    fn a_form_that_is_too_big_is_not_readable() {
        let form = |n: usize| {
            let list: Vec<_> = (0..n).map(|i| format!("\"f{i}\":\"text\"")).collect();
            fields(&format!("{{{}}}", list.join(",")))
        };
        assert_eq!(form(MAX_FIELDS).unwrap().len(), MAX_FIELDS);
        assert_eq!(form(MAX_FIELDS + 1), None);
        // Fields that are not shown count, too.
        let hidden: Vec<_> = (0..=MAX_FIELDS)
            .map(|i| format!("\"f{i}\":\"ip_location\""))
            .collect();
        assert_eq!(fields(&format!("{{{}}}", hidden.join(","))), None);
        let options = |n: usize| {
            let list = vec!["\"x\""; n].join(",");
            fields(&format!(
                "{{\"a\":{{\"type\":\"select\",\"options\":[{list}]}}}}"
            ))
        };
        assert_eq!(options(MAX_OPTIONS).unwrap()[0].options.len(), MAX_OPTIONS);
        assert_eq!(options(MAX_OPTIONS + 1), None);
    }

    #[test]
    fn the_form_id_stands_for_what_is_shown() {
        const CARD: &str = r#"{"license":"mit","extra_gated_heading":"H","extra_gated_prompt":"P",
            "extra_gated_description":"D","extra_gated_button_content":"B",
            "extra_gated_fields":{"A":"text","S":{"type":"select","options":[
            {"label":"One","value":"1"},{"label":"Two","value":"2"}]}}}"#;
        let id_of = |card: &str, change: fn(&mut AccessInfo)| {
            let mut info = AccessInfo {
                kind: RepoKind::Model,
                id: "org/m".to_owned(),
                gated: Some(GateMode::Auto),
                card: json(card),
                files: Vec::new(),
            };
            change(&mut info);
            form_id(&info, parse_fields(&info.card).as_deref())
        };
        let same = id_of(CARD, |_| {});
        assert_eq!(same.len(), 64);
        // Stable: a page that was open before an update of the server still works.
        assert_eq!(
            same,
            "ec203c14a082617c16ac56a79bef6280f8594604d7798a2b5f8a1d9722647bd1"
        );
        assert_eq!(id_of(CARD, |i| i.files.push("new".to_owned())), same);
        assert_eq!(id_of(&CARD.replace("mit", "other"), |_| {}), same);
        let mut seen = HashSet::from([same]);
        for (from, to) in [
            (r#""H""#, r#""H2""#),
            (r#""P""#, r#""P ""#),
            (r#""D""#, r#""D2""#),
            (r#""D""#, "null"),
            (r#""D""#, r#""""#),
            (r#""B""#, r#""B2""#),
            (r#""A":"text""#, r#""A2":"text""#),
            (r#""A":"text""#, r#""A":"country""#),
            (r#""A":"text""#, r#""A":"text","C":"checkbox""#),
            (r#""A":"text","#, ""),
            (r#""label":"One""#, r#""label":"Uno""#),
            (r#""value":"1""#, r#""value":"3""#),
            (r#"{"label":"One","value":"1"},"#, ""),
            // The form cannot be read, which is not the same as no form.
            (r#""A":"text""#, r#""A":7"#),
            (r#"{"A""#, r#"{},"x":{"A""#),
        ] {
            assert!(CARD.contains(from), "{from}");
            let id = id_of(&CARD.replacen(from, to, 1), |_| {});
            assert!(seen.insert(id), "{from} -> {to}");
        }
        let changes: [fn(&mut AccessInfo); 4] = [
            |i| i.kind = RepoKind::Dataset,
            |i| i.id = "org/n".to_owned(),
            |i| i.gated = Some(GateMode::Manual),
            |i| i.gated = None,
        ];
        for (i, change) in changes.into_iter().enumerate() {
            assert!(seen.insert(id_of(CARD, change)), "change {i}");
        }
        // The order of the fields and of the options.
        let parts = [r#""A":"text""#, r#"{"label":"One","value":"1"}"#];
        for (a, b) in [
            (r#"{"A":"text","S":"#, r#"{"S":"#),
            (parts[1], r#"{"label":"Two","value":"2"}"#),
        ] {
            let swapped = if a == parts[1] {
                CARD.replace(a, "@").replace(b, a).replace('@', b)
            } else {
                CARD.replace(a, b).replace("]}}}", r#"]},"A":"text"}}"#)
            };
            assert!(seen.insert(id_of(&swapped, |_| {})), "{swapped}");
        }
    }

    #[test]
    fn the_country_table() {
        assert_eq!(COUNTRIES.lines().count(), 249);
        let mut seen = HashSet::new();
        for line in COUNTRIES.lines() {
            let (code, _) = line.split_once('\t').unwrap();
            assert!(code.len() == 2 && code.bytes().all(|b| b.is_ascii_uppercase()));
            assert!(seen.insert(code), "{code}");
            for name in country_names(code).unwrap() {
                assert_eq!(country_code(name), Some(code), "{name}");
            }
        }
        assert_eq!(country_names("ES").unwrap().next(), Some("Spain"));
        assert_eq!(country_names("US").unwrap().next(), Some("United States"));
        assert!(country_names("").is_none() && country_names("XX").is_none());
        assert_eq!(country_code("united-states OF america"), Some("US"));
        assert_eq!(country_code("United States of America"), Some("US"));
        assert_eq!(country_code(""), None);
    }

    #[test]
    fn dates() {
        for ok in ["1990-01-31", "2024-02-29"] {
            assert!(is_date(ok), "{ok}");
        }
        for bad in [
            "",
            "1990-1-31",
            "1990-13-01",
            "2023-02-29",
            "31-01-1990",
            "1990/01/31",
            "1990-01-31 ",
            "+990-01-31",
            "199é-01-3",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }

    #[test]
    fn profile_rules() {
        let mut p = ada();
        p.first_name = "  Ada ".to_owned();
        p.country = "gb".to_owned();
        p.custom = vec![custom(" Phone ", "1"), custom("Fax", "")];
        let p = p.checked().ok().unwrap();
        assert!(p.first_name == "Ada" && p.country == "GB");
        assert!(p.custom[0].label == "Phone");
        assert!(Profile::default().checked().is_ok());

        let changes: [fn(&mut Profile); 9] = [
            |p| p.first_name = "x".repeat(501),
            |p| p.intended_use = "x".repeat(501),
            |p| p.date_of_birth = "31/01/1990".to_owned(),
            |p| p.country = "XX".to_owned(),
            |p| p.country = "Spain".to_owned(),
            |p| p.custom = (0..51).map(|i| custom(&i.to_string(), "x")).collect(),
            |p| p.custom = vec![custom("Phone", "1"), custom("phone:", "2")],
            |p| p.custom = vec![custom(" ?! ", "1")],
            |p| p.custom = vec![custom("a", &"x".repeat(501))],
        ];
        for (i, change) in changes.into_iter().enumerate() {
            let mut p = ada();
            change(&mut p);
            assert!(p.checked().is_err(), "change {i}");
        }
        let mut p = ada();
        p.intended_use = "é".repeat(500);
        p.custom = (0..50).map(|i| custom(&i.to_string(), "x")).collect();
        assert!(p.checked().is_ok());
    }

    #[test]
    fn answers_must_match_the_form() {
        let form = [
            field("Name", FieldType::Text),
            field("Born", FieldType::DatePicker),
            select("Job", &[("Student", "s")]),
            field("Terms", FieldType::Checkbox),
        ];
        let check = |json: &str| {
            let answers: BTreeMap<String, Answer> = serde_json::from_str(json).unwrap();
            check_answers(&form, &answers)
        };
        let good = r#"{"Name":"A","Born":"1990-01-31","Job":"s","Terms":true}"#;
        assert_eq!(check(good), Ok(()));
        for (from, to) in [
            (r#""Name":"A","#, ""),
            (r#""Name":"A""#, r#""Name":" ""#),
            (r#""Name":"A""#, r#""Name":true"#),
            (r#""Name":"A""#, r#""Name":"A","More":"x""#),
            ("1990-01-31", "yesterday"),
            (r#""Job":"s""#, r#""Job":"Student""#),
            ("true", "false"),
            ("true", "\"true\""),
            (r#","Terms":true"#, ""),
        ] {
            assert!(check(&good.replace(from, to)).is_err(), "{from} -> {to}");
        }
        assert_eq!(check_answers(&[], &BTreeMap::new()), Ok(()));
    }

    #[test]
    fn the_file_that_shows_access() {
        let pick = |files: &[&str]| {
            let files: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
            protected_file(&files).map(str::to_owned)
        };
        let public = [".gitattributes", "LICENSE", "license.txt", "README.md"];
        assert_eq!(pick(&public), None);
        assert_eq!(pick(&[]), None);
        assert_eq!(
            pick(&["README.md", "config.json", "x/model.safetensors"]).as_deref(),
            Some("x/model.safetensors")
        );
        assert_eq!(
            pick(&["LICENSE", "USE_POLICY.md"]).as_deref(),
            Some("USE_POLICY.md")
        );
    }
}
