use std::num::NonZeroU32;
use std::time::Instant;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::{params::LlamaModelParams, LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;

const SCHEMA: &str = r#"{"type":"object","properties":{
"type":{"enum":["livecpk","lua","stadium","download","loose"]},
"root":{"type":"string"},
"lua_modules":{"type":"array","items":{"type":"string"},"maxItems":4},
"needs_choice":{"type":"boolean"}},
"required":["type","root","lua_modules","needs_choice"],"additionalProperties":false}"#;

fn main() {
    let mut a = std::env::args().skip(1);
    let (path, input) = (a.next().expect("model"), a.next().expect("input file"));
    let user = std::fs::read_to_string(input).unwrap();
    let threads: i32 = a.next().and_then(|v| v.parse().ok()).unwrap_or(4);
    let mut backend = LlamaBackend::init().unwrap();
    backend.void_logs();
    let t = Instant::now();
    let model = LlamaModel::load_from_file(&backend, path, &LlamaModelParams::default()).unwrap();
    let load = t.elapsed();
    let system = "You read the file list and readme of a game mod and answer with JSON only: \
                  the mod type, the folder inside the archive that is the mod root, the Lua module \
                  file names to register, and whether the player must choose between alternatives.";
    let chat = [
        LlamaChatMessage::new("system".into(), system.into()).unwrap(),
        LlamaChatMessage::new("user".into(), user).unwrap(),
    ];
    let tmpl = model.chat_template(None).unwrap();
    let prompt = model.apply_chat_template(&tmpl, &chat, true).unwrap();
    let vocab = model.vocab();
    let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
    let params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(4096))
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let mut ctx = model.new_context(&backend, params).unwrap();
    let grammar = llama_cpp_2::json_schema_to_grammar(SCHEMA).unwrap();
    let mut sampler = LlamaSampler::chain_simple([
        LlamaSampler::grammar(&model, &grammar, "root").unwrap(),
        LlamaSampler::greedy(),
    ]);
    let mut batch = LlamaBatch::new(4096, 1);
    batch.add_sequence(&tokens, 0, false).unwrap();
    let t = Instant::now();
    ctx.decode(&mut batch).unwrap();
    let read = t.elapsed();
    let (mut out, mut n, t) = (Vec::new(), 0, Instant::now());
    let mut pos = tokens.len() as i32;
    while n < 200 {
        let tok = sampler.sample(&ctx, -1);
        if vocab.is_eog(tok) {
            break;
        }
        out.extend(vocab.token_to_piece(tok, false, None));
        batch.clear();
        batch.add(tok, pos, &[0], true).unwrap();
        ctx.decode(&mut batch).unwrap();
        pos += 1;
        n += 1;
    }
    let gen = t.elapsed();
    println!("{}", String::from_utf8_lossy(&out));
    println!(
        "load {:.2}s | read {} tok in {:.2}s ({:.0} tok/s) | wrote {} tok in {:.2}s ({:.0} tok/s)",
        load.as_secs_f64(),
        tokens.len(),
        read.as_secs_f64(),
        tokens.len() as f64 / read.as_secs_f64(),
        n,
        gen.as_secs_f64(),
        n as f64 / gen.as_secs_f64()
    );
}
