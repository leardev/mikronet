//! /openapi/v1.json: the API description, served without authentication like the .NET backend did
//! (useful for debugging and as context for agents). The document lives in data/openapi.json; the
//! test below fails until every route is documented there and every documented route exists.

use axum::Router;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::state::AppCtx;

pub const SPEC: &str = include_str!("../../data/openapi.json");

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/openapi/v1.json", get(spec))
}

async fn spec() -> Response {
    ([(CONTENT_TYPE, "application/json; charset=utf-8")], SPEC).into_response()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use regex::Regex;
    use serde_json::Value;

    use super::SPEC;

    const METHODS: [&str; 5] = ["get", "post", "put", "delete", "patch"];

    /// "/api/v1/clients/{id}" and "/api/v1/icons/resolve/{*name}" compare as ".../{}".
    fn normalize(path: &str) -> String {
        Regex::new(r"\{[^}]+\}").unwrap().replace_all(path, "{}").into_owned()
    }

    /// (METHOD, path) of every `.route(...)` call in src/api.
    fn registered_routes() -> BTreeSet<(String, String)> {
        let method_re = Regex::new(r"\b(get|post|put|delete|patch)\(").unwrap();
        let path_re = Regex::new(r#"^\s*"([^"]+)""#).unwrap();
        let mut out = BTreeSet::new();
        let mut paths = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api")];
        while let Some(path) = paths.pop() {
            if path.is_dir() {
                paths.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            let src = std::fs::read_to_string(path).unwrap();
            // Production code only (this file's own tests mention `.route(` too)
            let mut rest = src.split("#[cfg(test)]").next().unwrap();
            while let Some(i) = rest.find(".route(") {
                let after = &rest[i + ".route(".len()..];
                let mut depth = 1;
                let end = after
                    .char_indices()
                    .find(|(_, c)| {
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    })
                    .map(|(j, _)| j)
                    .unwrap_or(after.len());
                let call = &after[..end];
                if let Some(path) = path_re.captures(call).map(|c| c[1].to_string())
                    && path != "/openapi/v1.json"
                {
                    for m in method_re.captures_iter(call) {
                        out.insert((m[1].to_uppercase(), normalize(&path)));
                    }
                }
                rest = &after[end..];
            }
        }
        out
    }

    fn documented_routes() -> BTreeSet<(String, String)> {
        let spec: Value = serde_json::from_str(SPEC).unwrap();
        let mut out = BTreeSet::new();
        for (path, ops) in spec["paths"].as_object().unwrap() {
            for method in ops.as_object().unwrap().keys().filter(|m| METHODS.contains(&m.as_str())) {
                out.insert((method.to_uppercase(), normalize(path)));
            }
        }
        out
    }

    #[test]
    fn spec_is_an_openapi_document() {
        let spec: Value = serde_json::from_str(SPEC).unwrap();
        assert!(spec["openapi"].as_str().unwrap().starts_with("3."));
        assert!(spec.get("servers").is_none(), "paths stay relative to wherever the API is served");
    }

    #[test]
    fn every_route_is_documented_and_every_documented_route_exists() {
        let (registered, documented) = (registered_routes(), documented_routes());
        assert!(registered.len() > 100, "route scan found only {} routes", registered.len());
        let undocumented: Vec<_> = registered.difference(&documented).collect();
        let missing: Vec<_> = documented.difference(&registered).collect();
        assert!(undocumented.is_empty(), "routes missing from data/openapi.json: {undocumented:?}");
        assert!(missing.is_empty(), "data/openapi.json documents routes that do not exist: {missing:?}");
    }
}
