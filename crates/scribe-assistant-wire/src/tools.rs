//! The four tools as an assistant sees them (`docs/ASSISTANT-ACCESS.md`,
//! section 3). The limits in the schemas are what Scribe checks; a client may
//! ignore a schema.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// One tool, serialized with the field names MCP uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub annotations: ToolAnnotations,
}

/// Hints a client may use to decide what to ask the user about. The last two
/// mean nothing for a tool that only reads, so they are left out there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    pub read_only_hint: bool,
    pub open_world_hint: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
}

impl ToolAnnotations {
    fn reads() -> Self {
        Self {
            read_only_hint: true,
            open_world_hint: false,
            destructive_hint: None,
            idempotent_hint: None,
        }
    }

    fn adds() -> Self {
        Self {
            read_only_hint: false,
            open_world_hint: false,
            destructive_hint: Some(false),
            idempotent_hint: Some(true),
        }
    }
}

/// The tools, always all of them and in this order, whatever the assistant
/// may read.
pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "search_transcripts".into(),
            description: "Search the user's dictations and voice notes, newest first. With no input it returns the latest 10.".into(),
            input_schema: search_transcripts(),
            annotations: ToolAnnotations::reads(),
        },
        ToolDefinition {
            name: "save_note".into(),
            description: "Save a note in Scribe: either exact copies of transcripts, by id, or text you wrote. The user can undo it.".into(),
            input_schema: save_note(),
            annotations: ToolAnnotations::adds(),
        },
        ToolDefinition {
            name: "get_scribe_info".into(),
            description: "Look up Scribe's word lists, dictation stats, recent problems, status or backup.".into(),
            input_schema: get_scribe_info(),
            annotations: ToolAnnotations::reads(),
        },
        ToolDefinition {
            name: "propose_replacements".into(),
            description: "Suggest words Scribe gets wrong. Nothing changes until the user approves it in Scribe.".into(),
            input_schema: propose_replacements(),
            annotations: ToolAnnotations::adds(),
        },
    ]
}

fn search_transcripts() -> Value {
    json!({
        "type": "object",
        "properties": {
            "words": {
                "type": "string",
                "maxLength": 200,
                "description": "The phrase to find."
            },
            "from": {
                "type": "string",
                "format": "date",
                "description": "First local day, YYYY-MM-DD, included."
            },
            "to": {
                "type": "string",
                "format": "date",
                "description": "Last local day, YYYY-MM-DD, included."
            },
            "kind": {
                "type": "string",
                "enum": ["spoken", "dictations", "notes"],
                "default": "spoken",
                "description": "spoken is dictations and the user's own notes; it leaves out combined entries and notes an assistant saved."
            },
            "limit": {
                "type": "integer",
                "minimum": 1,
                "maximum": 50,
                "default": 10,
                "description": "Entries per page."
            },
            "cursor": {
                "type": "string",
                "description": "next_cursor from the previous answer, for the next page."
            }
        },
        "additionalProperties": false
    })
}

fn save_note() -> Value {
    json!({
        "type": "object",
        "properties": {
            "transcript_ids": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": 1,
                "maxItems": 50,
                "description": "Transcripts to copy word for word, oldest first, each under its local date and time; up to 100,000 characters in all. Give exactly one of transcript_ids and text."
            },
            "text": {
                "type": "string",
                "maxLength": 20000,
                "description": "A summary or other text. Give exactly one of transcript_ids and text."
            },
            "title": {
                "type": "string",
                "maxLength": 100,
                "description": "The note's first line. One line, optional."
            }
        },
        "additionalProperties": false
    })
}

fn get_scribe_info() -> Value {
    json!({
        "type": "object",
        "properties": {
            "subject": {
                "type": "string",
                "enum": ["words", "stats", "problems", "status", "backup"],
                "description": "What to look up."
            }
        },
        "required": ["subject"],
        "additionalProperties": false
    })
}

fn propose_replacements() -> Value {
    json!({
        "type": "object",
        "properties": {
            "suggestions": {
                "type": "array",
                "minItems": 1,
                "maxItems": 20,
                "items": {
                    "type": "object",
                    "properties": {
                        "heard": {
                            "type": "string",
                            "maxLength": 100,
                            "description": "What Scribe writes now."
                        },
                        "written": {
                            "type": "string",
                            "maxLength": 200,
                            "description": "What it should write."
                        },
                        "reason": {
                            "type": "string",
                            "maxLength": 200,
                            "description": "Why, for the user who decides."
                        },
                        "transcript_ids": {
                            "type": "array",
                            "items": { "type": "string" },
                            "maxItems": 10,
                            "description": "Transcripts that show it, optional."
                        }
                    },
                    "required": ["heard", "written", "reason"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["suggestions"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_tools_are_in_the_designs_order_and_round_trip() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "search_transcripts",
                "save_note",
                "get_scribe_info",
                "propose_replacements"
            ]
        );
        let json = serde_json::to_string(&tools).unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<ToolDefinition>>(&json).unwrap(),
            tools
        );
    }

    #[test]
    fn the_hints_are_the_designs() {
        let hints: Vec<Value> = tool_definitions()
            .iter()
            .map(|tool| serde_json::to_value(&tool.annotations).unwrap())
            .collect();
        let reads = json!({"readOnlyHint": true, "openWorldHint": false});
        let adds = json!({"readOnlyHint": false, "openWorldHint": false,
                          "destructiveHint": false, "idempotentHint": true});
        assert_eq!(hints, [reads.clone(), adds.clone(), reads, adds]);
    }

    /// Unknown fields are refused at every level, and a required field exists.
    #[test]
    fn every_schema_is_a_closed_object() {
        fn check(schema: &Value, at: &str) {
            if schema["type"] == "object" {
                assert_eq!(schema["additionalProperties"], false, "{at}");
                let properties = schema["properties"].as_object().unwrap();
                for name in schema["required"].as_array().into_iter().flatten() {
                    assert!(properties.contains_key(name.as_str().unwrap()), "{at}");
                }
                for (name, property) in properties {
                    check(property, &format!("{at}.{name}"));
                }
            }
            if schema["type"] == "array" {
                check(&schema["items"], &format!("{at}[]"));
            }
        }
        for tool in tool_definitions() {
            assert_eq!(tool.input_schema["type"], "object", "{}", tool.name);
            check(&tool.input_schema, &tool.name);
        }
    }
}
