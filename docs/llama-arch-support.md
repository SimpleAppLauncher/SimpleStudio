# llama.cpp b12359 architecture support

## Pinned build

- **Tag: `b12359`** — confirmed in `scripts/fetch_llama.sh:5` (`RELEASE="b12359"`),
  used to fetch `llama-${RELEASE}-bin-macos-arm64.tar.gz` from the
  `ggml-org/llama.cpp` releases page.
- The root `README.md` does **not** mention `b12359` or `llama.cpp`; it only
  describes the Tauri/Rust scaffold. `docs/handoff.md:31` does refer to
  `llama.cpp b12359` (flagging the Inkling GGUF as unsupported).

## Authoritative source fetched

- `https://raw.githubusercontent.com/ggml-org/llama.cpp/b12359/src/llama-arch.cpp`
  — `LLM_ARCH_NAMES` is the string→enum table; `llm_arch_from_string()` (line
  1324) matches these strings exactly, with no aliases.
- `https://raw.githubusercontent.com/ggml-org/llama.cpp/b12359/src/llama-model.cpp`
  — cross-checked against `llama_model_mapping()` cases.

Both URLs were fetched successfully at tag `b12359`. The list below has **172
architectures**, excluding the `(unknown)` sentinel. `clip` is present but
commented "dummy, only used by llama-quantize"; it is not a chat model.

## Supported architecture strings (b12359)

```
clip, llama, llama4, deci, falcon, grok, gpt2, gptj, gptneox, mpt, baichuan, starcoder, refact,
bert, modern-bert, nomic-bert, nomic-bert-moe, neo-bert, jina-bert-v2, jina-bert-v3, eurobert,
bloom, stablelm, qwen, qwen2, qwen2moe, qwen2vl, sensenova_u1, qwen3, flint, qwen3moe, clover_moe,
qwen3next, qwen3vl, qwen3vlmoe, qwen35, qwen35moe, clef, vllm-decision2, qwen4exp, phi2, phi3,
phimoe, plamo, plamo2, plamo3, codeshell, orion, internlm2, minicpm, minicpm3, gemma, gemma2,
gemma3, gemma3n, gemma4, gemma4-assistant, gemma-embedding, gemma-embedding2, starcoder2, mamba,
mamba2, maple, jamba, falcon-h1, xverse, command-r, cohere2, cohere2moe, dbrx, olmo, olmo2, olmoe,
muse-glimmer, muse-spark, openelm, arctic, deepseek, deepseek2, deepseek2-ocr, deepseek32,
deepseek4, deepseek41, xing4_0, chatglm, glm4, glm4moe, glm-dsa, bitnet, t5, t5encoder, jais, jais2,
nemotron, nemotron_h, nemotron_h_moe, metis16, exaone, exaone4, exaone-moe, rwkv6, rwkv6qwen2,
rwkv7, arwkv7, granite, granitemoe, granitehybrid, graniteswitch, granite_swa, chameleon,
wavtokenizer-dec, plm, bailingmoe, bailingmoe2, bailingmoe3, dots1, dots3note, arcee, afmoe, laguna,
ernie4_5, ernie4_5-moe, hunyuan-moe, hunyuan-dense, hunyuan_vl, hy_v3, hy_v4, smollm3, gpt-oss,
lfm2, lfm2moe, lfm3, dream, smallthinker, llada, llada-moe, seed_oss, grovemoe, apertus, minimax-01,
hrm_text, limite, minimax-m2, minimax-m3, cogvlm, rnd1, pangu-embedded, mistral3, eagle3, dflash,
mistral4, mistral-large4, paddleocr, mimo2, step35, spark2_5, llama-embed, maincoder, maion-coder,
kimi-linear, kimi-k3, kimi-k31, glm5-next, talkie, mellum, nanbeige, qwen3tts, pockettts,
k2-horizon, beam, kolibri1, ricursive
```

## Local inventory cross-reference

Source: `artifacts/models-inventory.json` (generated 2026-11-24). "runnable"
means the model's `general.architecture` / `metadata.architecture` string is
recognized by this exact build; it does not certify mmproj or runtime flags.
No GGUF entry is missing an `architecture` value (none reported as `unknown`).

| model name | architecture | runnable by b12359 | note |
| --- | --- | --- | --- |
| Inkling-2-Mini-Uncensored-GGUF | `inkling2_loop` | **no** | String absent from `LLM_ARCH_NAMES`; `docs/handoff.md:31` also flags this GGUF as unsupported. Its `mmproj-...gguf` file is `clip` (dummy, quantize-only). |
| LFM3-1.7B-GGUF | `lfm3` | **yes** | Exact match in `LLM_ARCH_NAMES` and `llama_model_mapping()` (`LLM_ARCH_LFM3`). |
| LFM3-Omni-2B-GGUF | `lfm3` | **yes** | Exact match; bundle also contains an `mmproj-...gguf` file with architecture `clip` (dummy, quantize-only). |

### Out of scope: MLX models

The remaining inventory entries are MLX safetensors models, **not llama.cpp
models**, so they are excluded from the table above:

- `Ternary-Bonsai-2-27B-Uncensored-Heretic-v2-mlx-2bit-compact`
- `gemma-4-12B-it-qat-uncensored-heretic-mlx-4Bit`
- `Inkling-2-Mini-LookAtMyQuant-5.4GB`
