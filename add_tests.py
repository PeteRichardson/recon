"""Insert the #715 tests into src/generate.rs ahead of the implementation."""

from pathlib import Path

path = Path("src/generate.rs")
text = path.read_text()

helper_anchor = """        /// A one-shot HTTP server on a local port (#695): it takes one"""

helper = '''        /// The provider speaking `protocol` at `base_url`, with a model id
        /// set so no discovery call runs (#715).
        fn model_speaking(protocol: Protocol, base_url: &str) -> ProviderModel {
            let config = crate::config::ModelConfig {
                protocol: Some(
                    if protocol == Protocol::Anthropic {
                        "anthropic"
                    } else {
                        "openai"
                    }
                    .to_string(),
                ),
                base_url: base_url.to_string(),
                model: Some("m".to_string()),
                timeout_s: std::num::NonZeroU64::new(5),
                api_key_env: Some("RECON_TEST_KEY_THAT_IS_NOT_SET".to_string()),
            };
            ProviderModel::new(ProviderSettings::from_config(&config))
        }

'''

assert text.count(helper_anchor) == 1
text = text.replace(helper_anchor, helper + helper_anchor)

tests_anchor = """        /// #693: the three `the_live_*` shapes below are the live service's"""

tests = '''        /// #715, on the wire, with the reply a real OpenAI-protocol server
        /// sent when its budget ran out: `finish_reason: "length"`, and the
        /// whole completion spent on reasoning, so `content` is null. The
        /// answer used to read "the answer had no content" — a wire detail
        /// that says nothing about the budget, and nothing to act on.
        #[test]
        fn an_openai_answer_that_ran_out_of_tokens_is_refused_with_the_reason() {
            let reply = serde_json::json!({
                "choices": [{
                    "finish_reason": "length",
                    "message": {"content": null, "reasoning_content": "The user's"}
                }],
                "usage": {
                    "completion_tokens": 3,
                    "completion_tokens_details": {"reasoning_tokens": 3}
                }
            });
            let (base_url, _server) = stub_server(Duration::ZERO, reply);
            let model = model_speaking(Protocol::OpenAi, &base_url);
            let error = model
                .generate("instructions", "the request", &Cancel::default())
                .expect_err("a cut-off answer was shown as a pattern");
            assert!(
                error.contains("cut off"),
                "the error does not say the answer was cut off: {error}"
            );
            assert!(
                error.contains("token"),
                "the error does not name what ran out: {error}"
            );
            assert!(
                !error.contains("no content"),
                "the error still reports the wire detail: {error}"
            );
        }

        /// #715, on the wire, with the Anthropic shape: `stop_reason` says the
        /// budget ran out, and thinking tokens are all that is left of the
        /// answer. Same refusal, and it names the budget, which on this
        /// protocol is recon's own.
        #[test]
        fn an_anthropic_answer_that_ran_out_of_tokens_is_refused_with_the_reason() {
            // The protocol asks for a key: a variable of its own, as the
            // consolidation test's is.
            unsafe { std::env::set_var("RECON_TEST_ANTHROPIC_KEY_715", "test-key") };
            let reply = serde_json::json!({
                "type": "message",
                "content": [{"type": "thinking", "thinking": "The user wants "}],
                "stop_reason": "max_tokens",
                "usage": {"input_tokens": 40, "output_tokens": 1024}
            });
            let (base_url, _server) = stub_server(Duration::ZERO, reply);
            let model = ProviderModel::new(ProviderSettings::from_config(
                &crate::config::ModelConfig {
                    protocol: Some("anthropic".to_string()),
                    base_url,
                    model: Some("m".to_string()),
                    timeout_s: std::num::NonZeroU64::new(5),
                    api_key_env: Some("RECON_TEST_ANTHROPIC_KEY_715".to_string()),
                },
            ));
            let error = model
                .generate("instructions", "the request", &Cancel::default())
                .expect_err("a cut-off answer was shown as a pattern");
            assert!(
                error.contains("cut off"),
                "the error does not say the answer was cut off: {error}"
            );
            assert!(
                error.contains(&MAX_TOKENS.to_string()),
                "the error does not name the budget: {error}"
            );
        }

'''

assert text.count(tests_anchor) == 1
text = text.replace(tests_anchor, tests + tests_anchor)
path.write_text(text)
print("inserted")