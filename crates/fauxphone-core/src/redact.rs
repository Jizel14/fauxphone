//! Removes secret values from everything that is kept.

use fauxphone_model::Event;
use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct Redactor(Vec<String>);

impl Redactor {
    /// Values shorter than 4 characters are ignored: replacing them would destroy the report and hide nothing.
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut values: Vec<_> = values.into_iter().filter(|v| v.len() >= 4).collect();
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Redactor(values)
    }

    pub fn text(&self, text: &str) -> String {
        self.0.iter().fold(text.to_string(), |t, secret| t.replace(secret, "[secret]"))
    }

    pub fn event(&self, event: &mut Event) {
        if self.0.is_empty() {
            return;
        }
        event.kind = self.text(&event.kind);
        event.data = std::mem::take(&mut event.data).into_iter().map(|(k, v)| (self.text(&k), self.value(v))).collect();
    }

    fn value(&self, value: Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(a) => a.into_iter().map(|v| self.value(v)).collect(),
            Value::Object(o) => o.into_iter().map(|(k, v)| (self.text(&k), self.value(v))).collect(),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauxphone_model::Time;

    #[test]
    fn secrets_disappear_from_nested_data() {
        let r = Redactor::new(["hunter22".to_string(), "x".to_string()]);
        let mut e = Event::new(Time(0), "app", "log").with("line", serde_json::json!({"a": ["token hunter22 x"]}));
        r.event(&mut e);
        assert_eq!(e.signature(), r#"app/log {"line":{"a":["token [secret] x"]}}"#);
    }
}
