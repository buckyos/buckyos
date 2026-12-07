use serde_json::{Map, Value};

const CALLS: &[&str] = &["function_calls", "calls"];

#[derive(Debug, PartialEq)]
pub(super) struct DsmlCall {
    pub name: String,
    pub arguments: Map<String, Value>,
}

pub(super) fn split_trailing_calls(text: &str) -> Option<(&str, Vec<DsmlCall>)> {
    let start = text
        .rmatch_indices('<')
        .map(|(index, _)| index)
        .find(|index| open_calls(&text[*index..]).is_some())?;
    let calls = parse_block(&text[start..])?;
    Some((&text[..start], calls))
}

fn parse_block(text: &str) -> Option<Vec<DsmlCall>> {
    let mut rest = open_calls(text)?;
    let mut calls = Vec::new();
    loop {
        if let Some(after) = close_tag(rest, CALLS) {
            if !after.trim().is_empty() {
                return None;
            }
            break;
        }
        let (name, after) = attribute(open_tag(rest, "invoke")?, "name")?;
        if name.is_empty() {
            return None;
        }
        rest = after.trim_start().strip_prefix('>')?;
        let mut arguments = Map::new();
        loop {
            if let Some(after) = close_tag(rest, &["invoke"]) {
                rest = after;
                break;
            }
            let (parameter, after) = attribute(open_tag(rest, "parameter")?, "name")?;
            let (string, after) = attribute(after, "string")?;
            let (raw, after) = parameter_value(after.trim_start().strip_prefix('>')?)?;
            let value = match string {
                "true" => Value::String(raw.to_string()),
                "false" => serde_json::from_str(raw.trim()).ok()?,
                _ => return None,
            };
            if parameter.is_empty() || arguments.insert(parameter.to_string(), value).is_some() {
                return None;
            }
            rest = after;
        }
        calls.push(DsmlCall {
            name: name.to_string(),
            arguments,
        });
    }
    (!calls.is_empty()).then_some(calls)
}

fn open_calls(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('<')?;
    let rest = marker(rest)?;
    let rest = CALLS.iter().find_map(|name| rest.strip_prefix(name))?;
    rest.trim_start().strip_prefix('>')
}

fn open_tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let rest = marker(text.trim_start().strip_prefix('<')?)?;
    rest.strip_prefix(name)
        .filter(|after| after.starts_with(char::is_whitespace))
}

fn close_tag<'a>(text: &'a str, names: &[&str]) -> Option<&'a str> {
    let rest = marker(text.trim_start().strip_prefix("</")?)?;
    let rest = names.iter().find_map(|name| rest.strip_prefix(name))?;
    rest.trim_start().strip_prefix('>')
}

fn marker(text: &str) -> Option<&str> {
    let rest = bars(text)?.trim_start().strip_prefix("DSML")?;
    Some(bars(rest.trim_start())?.trim_start())
}

fn bars(text: &str) -> Option<&str> {
    let rest = text.trim_start_matches(['｜', '|']);
    (rest.len() < text.len()).then_some(rest)
}

fn attribute<'a>(text: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
    let rest = text
        .trim_start()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?
        .trim_start()
        .strip_prefix('"')?;
    let end = rest.find('"')?;
    Some((&rest[..end], &rest[end + 1..]))
}

fn parameter_value(text: &str) -> Option<(&str, &str)> {
    text.match_indices("</").find_map(|(index, _)| {
        close_tag(&text[index..], &["parameter"]).map(|after| (&text[..index], after))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn splits_the_trailing_block_deepseek_wrote_as_text() {
        let text = "Done.\n\n<｜｜DSML｜｜ calls>\n<｜｜DSML｜｜ invoke name=\"report\">\n<｜｜DSML｜｜ parameter name=\"is_end\" string=\"false\">true</｜｜DSML｜｜ parameter>\n<｜｜DSML｜｜ parameter name=\"report\" string=\"true\">## 本轮\n- a </b> \"quoted\"</｜｜DSML｜｜ parameter>\n<｜｜DSML｜｜ parameter name=\"result\" string=\"false\">{\"decision\": \"acted\", \"pending\": [\"x\"]}</｜｜DSML｜｜ parameter>\n</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>\n";
        let (prefix, calls) = split_trailing_calls(text).unwrap();
        assert_eq!(prefix, "Done.\n\n");
        assert_eq!(
            calls,
            vec![DsmlCall {
                name: "report".into(),
                arguments: args(json!({
                    "is_end": true,
                    "report": "## 本轮\n- a </b> \"quoted\"",
                    "result": {"decision": "acted", "pending": ["x"]}
                })),
            }]
        );
    }

    #[test]
    fn reads_the_documented_spelling_and_several_invokes() {
        let text = "<｜DSML｜function_calls>\n<｜DSML｜invoke name=\"read\">\n<｜DSML｜parameter name=\"path\" string=\"true\">a.txt</｜DSML｜parameter>\n</｜DSML｜invoke>\n<｜DSML｜invoke name=\"list\">\n</｜DSML｜invoke>\n</｜DSML｜function_calls>";
        let (prefix, calls) = split_trailing_calls(text).unwrap();
        assert_eq!(prefix, "");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].arguments, args(json!({"path": "a.txt"})));
        assert_eq!(calls[1].name, "list");
        assert!(calls[1].arguments.is_empty());
    }

    #[test]
    fn leaves_text_that_is_not_one_complete_trailing_block() {
        let block = "<｜DSML｜function_calls>\n<｜DSML｜invoke name=\"read\">\n<｜DSML｜parameter name=\"path\" string=\"true\">a</｜DSML｜parameter>\n</｜DSML｜invoke>\n</｜DSML｜function_calls>";
        for text in [
            "plain answer".to_string(),
            format!("{block}\nand then more prose"),
            block.replace("</｜DSML｜function_calls>", ""),
            block.replace("string=\"true\">a<", "string=\"false\">a<"),
            block.replace(" string=\"true\"", ""),
            block.replace("name=\"read\"", "name=\"\""),
            "<｜DSML｜function_calls>\n</｜DSML｜function_calls>".to_string(),
            "the tag <｜DSML｜function_calls> starts a block".to_string(),
        ] {
            assert!(split_trailing_calls(&text).is_none(), "{text}");
        }
    }
}
