//! Reads what an assistant gave a tool. A client may ignore the tool's
//! schema, so every limit is checked here, and the error says what is wrong.

use std::ops::RangeInclusive;

use chrono::NaiveDate;
use scribe_assistant_wire::ToolError;
use serde_json::{Map, Value};

/// How much of a field's name an error repeats.
const NAME_SHOWN: usize = 60;

pub(super) struct Input<'a> {
    fields: Option<&'a Map<String, Value>>,
    /// What an error puts before a field's name, as `suggestions[0].`.
    within: String,
}

impl<'a> Input<'a> {
    /// `arguments` with no fields but `known`.
    pub fn new(arguments: &'a Value, known: &[&str]) -> Result<Self, ToolError> {
        let fields = match arguments {
            Value::Null => None,
            Value::Object(fields) => Some(fields),
            _ => return Err(ToolError::bad_input("arguments", "must be an object")),
        };
        Self::of(fields, known, String::new())
    }

    fn of(
        fields: Option<&'a Map<String, Value>>,
        known: &[&str],
        within: String,
    ) -> Result<Self, ToolError> {
        let unknown = fields
            .into_iter()
            .flat_map(Map::keys)
            .find(|name| !known.contains(&name.as_str()));
        if let Some(name) = unknown {
            let name: String = name.chars().take(NAME_SHOWN).collect();
            return Err(ToolError::bad_input(
                &format!("{within}{name}"),
                &format!("unknown, the inputs are {}", known.join(", ")),
            ));
        }
        Ok(Self { fields, within })
    }

    fn get(&self, field: &str) -> Option<&'a Value> {
        self.fields?.get(field)
    }

    /// That `field` is `wrong`.
    pub fn bad(&self, field: &str, wrong: &str) -> ToolError {
        ToolError::bad_input(&format!("{}{field}", self.within), wrong)
    }

    /// From 1 to `most` objects, with no fields but `known`.
    pub fn objects(
        &self,
        field: &str,
        known: &[&str],
        most: usize,
    ) -> Result<Vec<Self>, ToolError> {
        let given = self
            .get(field)
            .and_then(Value::as_array)
            .filter(|objects| (1..=most).contains(&objects.len()))
            .ok_or_else(|| self.bad(field, &format!("must be a list of 1 to {most} objects")))?;
        given
            .iter()
            .enumerate()
            .map(|(index, object)| {
                let name = format!("{field}[{index}]");
                let fields = object.as_object();
                let fields = fields.ok_or_else(|| self.bad(&name, "must be an object"))?;
                Self::of(Some(fields), known, format!("{}{name}.", self.within))
            })
            .collect()
    }

    /// As [`Self::text`], for a field that has to be there.
    pub fn required_text(&self, field: &str, longest: usize) -> Result<&'a str, ToolError> {
        self.text(field, longest)?
            .ok_or_else(|| self.not_text(field, longest))
    }

    fn not_text(&self, field: &str, longest: usize) -> ToolError {
        let longest = grouped(longest);
        self.bad(
            field,
            &format!("must be text of up to {longest} characters"),
        )
    }

    pub fn text(&self, field: &str, longest: usize) -> Result<Option<&'a str>, ToolError> {
        let Some(value) = self.get(field) else {
            return Ok(None);
        };
        match value.as_str() {
            Some(text) if text.chars().count() <= longest => Ok(Some(text)),
            _ => Err(self.not_text(field, longest)),
        }
    }

    pub fn number(&self, field: &str, from: u32, to: u32) -> Result<Option<u32>, ToolError> {
        let Some(value) = self.get(field) else {
            return Ok(None);
        };
        value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .filter(|number| (from..=to).contains(number))
            .map(Some)
            .ok_or_else(|| {
                ToolError::bad_input(
                    field,
                    &format!("must be a whole number from {from} to {to}"),
                )
            })
    }

    pub fn day(&self, field: &str) -> Result<Option<NaiveDate>, ToolError> {
        let Some(value) = self.get(field) else {
            return Ok(None);
        };
        value
            .as_str()
            // Without this, "2026-1-2" and "+2026-01-02" are days too.
            .filter(|text| text.len() == 10 && !text.starts_with(['+', '-']))
            .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
            .map(Some)
            .ok_or_else(|| ToolError::bad_input(field, "must be a date written as YYYY-MM-DD"))
    }

    pub fn one_of<T: Copy>(
        &self,
        field: &str,
        choices: &[(&str, T)],
    ) -> Result<Option<T>, ToolError> {
        let Some(value) = self.get(field) else {
            return Ok(None);
        };
        choices
            .iter()
            .find(|(name, _)| value.as_str() == Some(name))
            .map(|(_, choice)| Some(*choice))
            .ok_or_else(|| Self::not_one_of(field, choices))
    }

    pub fn required_one_of<T: Copy>(
        &self,
        field: &str,
        choices: &[(&str, T)],
    ) -> Result<T, ToolError> {
        self.one_of(field, choices)?
            .ok_or_else(|| Self::not_one_of(field, choices))
    }

    fn not_one_of<T>(field: &str, choices: &[(&str, T)]) -> ToolError {
        let names: Vec<&str> = choices.iter().map(|(name, _)| *name).collect();
        ToolError::bad_input(field, &format!("must be one of {}", names.join(", ")))
    }

    /// As many texts as `count` says, each once and in the order they came.
    pub fn texts(
        &self,
        field: &str,
        count: RangeInclusive<usize>,
    ) -> Result<Option<Vec<&'a str>>, ToolError> {
        let Some(value) = self.get(field) else {
            return Ok(None);
        };
        let given = value
            .as_array()
            .filter(|texts| count.contains(&texts.len()))
            .and_then(|texts| texts.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
            .ok_or_else(|| {
                let (from, to) = (count.start(), count.end());
                self.bad(field, &format!("must be a list of {from} to {to} texts"))
            })?;
        let mut texts = Vec::with_capacity(given.len());
        for text in given {
            if !texts.contains(&text) {
                texts.push(text);
            }
        }
        Ok(Some(texts))
    }
}

/// `20,000`, as the design writes the limits.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_limit_is_written_as_the_design_writes_it() {
        for (number, text) in [(100, "100"), (20_000, "20,000"), (1_234_567, "1,234,567")] {
            assert_eq!(grouped(number), text);
        }
    }

    #[test]
    fn a_day_has_one_way_to_be_written() {
        for (text, good) in [
            ("2026-12-28", true),
            ("2024-02-29", true),
            ("2026-02-29", false),
            ("2026-1-2", false),
            ("+026-01-02", false),
            ("2026-12-28T00:00:00Z", false),
            ("today", false),
            ("", false),
        ] {
            let given = json!({ "from": text });
            let input = Input::new(&given, &["from"]).unwrap();
            match input.day("from") {
                Ok(day) => {
                    assert!(good, "{text}");
                    assert_eq!(day.unwrap().to_string(), text);
                }
                Err(error) => {
                    assert!(!good, "{text}");
                    assert_eq!(error.message, "from: must be a date written as YYYY-MM-DD.");
                }
            }
        }
    }

    #[test]
    fn an_unknown_field_is_refused_and_not_repeated_in_full() {
        let given = json!({ "x".repeat(5000): 1 });
        let error = Input::new(&given, &["words"]).err().unwrap();
        assert_eq!(
            error.message,
            format!("{}: unknown, the inputs are words.", "x".repeat(60))
        );
        for not_an_object in [json!([]), json!("words"), json!(1)] {
            let error = Input::new(&not_an_object, &["words"]).err().unwrap();
            assert_eq!(error.message, "arguments: must be an object.");
        }
        assert!(Input::new(&Value::Null, &["words"]).is_ok());
    }
}
