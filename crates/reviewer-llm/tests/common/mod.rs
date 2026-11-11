#![allow(dead_code)]

use reviewer_llm::{LayerInput, NodeInput, OrderingInput};

pub fn node(id: &str, layer: &str, path: &str) -> NodeInput {
    NodeInput {
        id: id.into(),
        kind: "function".into(),
        symbol: Some(format!("sym_{id}")),
        path: path.into(),
        layer: layer.into(),
        module: Some("widgets".into()),
        diff: format!("@@ -1,1 +1,2 @@\n-old {id}\n+new {id}\n"),
        depends_on: vec![],
        used_by: vec![],
        noise: false,
    }
}

/// A synthetic PR: three layers, four real nodes, plus a lockfile that must never be sent.
pub fn sample_input() -> OrderingInput {
    let mut api = node("n_api", "API", "src/api.py");
    api.depends_on = vec!["n_model".into()];
    let mut model = node("n_model", "Models", "src/model.py");
    model.used_by = vec!["n_api".into()];
    let mut lock = node("n_lock", "Config", "poetry.lock");
    lock.diff = "+LOCKFILE-SECRET-CONTENT\n".into();
    OrderingInput {
        title: "Add widget endpoint".into(),
        body: "Adds a widget endpoint and the model behind it.".into(),
        layers: vec![
            LayerInput {
                name: "Models".into(),
                description: Some("Data models".into()),
            },
            LayerInput {
                name: "API".into(),
                description: None,
            },
            LayerInput {
                name: "Tests".into(),
                description: None,
            },
        ],
        nodes: vec![
            model,
            api,
            node("n_test", "Tests", "tests/test_api.py"),
            node("n_util", "API", "src/util.py"),
            lock,
        ],
        noise_paths: vec!["poetry.lock".into()],
    }
}
