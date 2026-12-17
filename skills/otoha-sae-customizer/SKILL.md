---
name: otoha-sae-customizer
description: Use when the user wants to customize an Otoha V2 Chinese Pinyin IME model (Otoha V2 Flash 1217 or Pro 1215) using the official BatchTopK SAE bundle—preferring a tiny Sparse JumpReLU Feature Patch (`sae_patch.safetensors`, <0.02 ms runtime overhead) with offline linear weight folding (`proj_scale` / `bias_steer`) as fallback—verify zero regression, and install into Otoha.
---

# Otoha V2 SAE Model Customizer (Agent SOP)

You are helping a user customize a local **Otoha V2** Chinese Pinyin IME neural model using its official **BatchTopK SAE** bundle. All steps run on **CPU in seconds**.

- **Primary mechanism (Default)**: Compile the edited features ($r \le 32$ per site) into a **Sparse `JumpReLU` Feature Patch** (`sae_patch.safetensors`, `10–64 KiB`, `< 0.02 ms` per sentence in `otoha-rt`). It preserves exact one-sided threshold gating so unrelated inputs receive **strictly zero perturbation**, is bound strictly to a single OMP model (`model_id` + `checkpoint_sha256`), and can be hot-imported without repacking the 55 MiB `.omp` (or embedded inside a custom `.omp`).
- **Fallback mechanism**: Offline linear weight folding (`proj_scale` / `bias_steer`) into `weights.safetensors` when targeting a third-party runtime without patch hooks or when only a very mild global style nudge is needed.

---

## 0. Triage First (Do NOT Edit Neural Circuits When a Lexicon Fix Is Better)

Classify every user request before touching SAE features:

- **Use User Phrases / OLP v1 Lexicon instead of SAE** for:
  - Rare proper nouns, brand/project codenames, company jargon, or fixed multi-word phrases missing from the base lexicon;
  - Exact custom abbreviations.
  Tell the user clearly and offer to generate a user-phrases list or OLP patch instead.
- **Use SAE Customization** when:
  - Target characters already exist in the vocabulary, yet the model picks the wrong homophone under specific contexts;
  - A stubborn high-frequency static collocation overrides the user's preferred phrasing (`dec_engram` / `dec_ffn_last`);
  - The user wants to adjust overall tone or domain sensitivity (colloquial vs. formal, software/medical/finance/ACG).

---

## 1. Verify Input Artifacts & Checksums

Confirm the working directory has:
1. Source BF16 checkpoint (`.pt`) whose SHA-256 **exactly matches** `manifest.json["checkpoint_sha256"]` in the SAE bundle (Flash 1217: `d6b10f3b11652728580f3775a5cd31c355e3f149b71004206bf7de31da28d02f`; Pro 1215: `45a612aab04e741f3b4f788d98c3c004ac6f942e20c4207bf34832093c11286d`);
2. Unpacked SAE bundle directory containing:
   - `manifest.json`
   - `sae_weights.safetensors` (includes calibrated per-feature `thresholds`)
   - `features.jsonl`
   - `sanity_100.jsonl`
   - `tools/sae_customize_model.py`
3. If exporting a standalone custom `.omp` (fallback or embedded-patch `.omp`), a valid base `lexicon.olex` (OMP v2.0 strictly requires an embedded base `lexicon.olex`; you may reuse the one inside `~/.local/share/otoha/models/<official_model_id>/lexicon.olex` or `~/.otoha/models/<official_model_id>/lexicon.olex`).

Never proceed if `checkpoint_sha256` does not match the `.pt` file—SAE directions and thresholds are strictly bound to the exact checkpoint they were trained on and are rejected at runtime if mismatched.

---

## 2. Site Map (Choose the Right Surgical Target)

`sae_patch.safetensors` uses 6 canonical site keys across both Flash 1217 and Pro 1215 (`build-patch` automatically maps model-specific bundle site names such as `ctx_enc_2`/`ctx_enc_3`, `enc_ctx_3`/`enc_ctx_4`, `dec_ffn_4` to their canonical runtime keys):

| Canonical `sae_patch` Key | Bundle Site Name (Flash / Pro) | Dim `d` | Role in Otoha V2 Circuit | Best Used For |
| :--- | :--- | :---: | :--- | :--- |
| `ctx_enc_last` | `ctx_enc_2` / `ctx_enc_3` | `256` / `384` | Causal context encoder post-`final_norm` output (topic / domain / `<TURN>` detector) | Tuning sensitivity to a domain or conversation boundary |
| `enc_ctx_inj` | `enc_ctx_3` / `enc_ctx_4` | `256` / `512` | Pinyin encoder context injection sublayer delta | Fixing context-dependent word segmentation / syllable grouping |
| `dec_ctx_1` | `dec_ctx_1` | `256` / `512` | Decoder layer 1 context write sublayer delta | Mild context steering |
| `dec_ctx_3` | `dec_ctx_3` | `256` / `512` | Decoder layer 3 primary context write sublayer delta | Targeted "context A → homophone X" disambiguation fixes |
| `dec_ffn_last` | `dec_ffn_4` | `256` / `512` | Final wide SwiGLU FFN sublayer delta (~3× amplifier) | Strong homophone disambiguation or overall colloquial/formal tone |
| `dec_engram` | `dec_engram` | `256` / `512` | Static dual-modal Engram prior sublayer delta | Conditionally suppressing an overly aggressive static collocation prior |

---

## 3. Standard 5-Step Workflow (Mandatory)

### Step 1: Build a Two-Part Evaluation Set
Save `user_targets.jsonl` containing:
- **Positive targets**: the user's 5–20 real cases (`{"context": "...", "pinyin": ["si", "suo"], "expected": "死锁"}`);
- **Minimal-pair negative controls**: for every homophone fix, include at least 1 opposite-context control where the OTHER homophone SHOULD still win (e.g., `context: "他低头陷入了沉重的"`, `pinyin: ["si", "suo"]`, `expected: "思索"`).

### Step 2: Retrieve & Rank Candidate SAE Features
Query `features.jsonl` programmatically (`python3` / `jq` / `rg`) — never invent feature IDs:
- Match `top_promoted_hanzi` / `top_suppressed_hanzi` against target vs. unwanted characters;
- Match `top_activating_examples` against the user's domain/context;
- Prefer sparse, monosemantic features (`firing_rate` in `0.0005` – `0.05`) over ultra-dense generic features (`> 0.15`).

### Step 3: Run Forward Activation & Causal Probe on CPU
Run `sae_customize_model.py probe` on `user_targets.jsonl`:
- Confirm candidate `(site, feature_id)` actually exceeds its calibrated `threshold` on the positive targets while staying **`0` (below threshold)** on negative controls;
- Discard features that fail to cleanly separate positive targets from negative controls.

### Step 4: Draft Minimal `edits.json`
Keep edits minimal (typically **1–8 features** across all sites, max 32 per site).

#### Preferred Mode: `jumprelu_patch` (Default)
```json
{
  "mode": "jumprelu_patch",
  "base_model_id": "otoha-v2-flash-1217-w4dec-i8",
  "patch_name": "flash-1217-custom",
  "edits": [
    {
      "site": "dec_ctx_3",
      "feature_id": 412,
      "scale": 0.35,
      "shift": 0.0,
      "threshold_offset": 0.0,
      "reason": "Boost systems/programming context relay only when feature 412 fires"
    }
  ]
}
```
- Exact `sae_patch.safetensors` schema (matched bit-for-bit by `otoha-rt`):
  - `__metadata__`: `format = "otoha_sae_patch/1.0"`, `checkpoint_sha256`, `patch_name`, `edits_json`;
  - Per active canonical `<site>` (`1 <= r <= 32`, all `F32` C-contiguous): `<site>.w_enc [r,d]`, `<site>.eff_bias [r]`, `<site>.threshold [r]`, `<site>.w_dec [r,d]`, `<site>.scale [r]`, `<site>.shift [r]`;
  - Order-independent runtime math: evaluate all `z[i] = dot(w_enc[i], y_orig) + eff_bias[i]` against unmodified `y_orig`, accumulate `dy += (scale[i] * z[i] + shift[i]) * w_dec[i]` wherever `z[i] > threshold[i]`, then add `dy` once.
- Safe starting bounds: `scale` in `[-0.50, +0.60]`, `shift` in `[-0.25, +0.25]`. Setting `scale = -1.0, shift = 0.0` cleanly ablates the feature only when it fires.

#### Fallback Mode: `linear_fold` (Only When Patch Hooks Are Unavailable or Mild Global Style Nudge)
Use `op: "proj_scale"` (`beta` in `[-0.50, +0.50]`) or `op: "bias_steer"` (`alpha` in `[-0.35, +0.35]`). Because linear folding lacks one-sided `JumpReLU` thresholding, expect tighter margins on minimal-pair negative controls and be conservative with magnitudes.

### Step 5: Mandatory Regression Gate Before Delivery
Run `sae_customize_model.py eval` comparing **Baseline vs. Customized** (Beam=3) on ALL THREE sets:
1. Positive targets (`user_targets.jsonl`)
2. Minimal-pair negative controls
3. Built-in `sanity_100.jsonl` (100 general-domain anchor cases)

**Hard Gate (DO NOT BYPASS):**
- Positive targets show clear improvement;
- Negative controls do **not** collapse;
- `sanity_100.jsonl` accuracy drop is **`<= 1.0 pp`** (ideally `0.0 pp`).

If the gate fails, tighten `threshold_offset` (`+0.1 ~ +0.3`), dial back `scale`/`shift`, swap to sparser features, or drop offending edits and re-evaluate.

---

## 4. Build, Verify & Hand Off

- **For `jumprelu_patch` (default)**:
  1. Run `sae_customize_model.py build-patch` to emit `<patch_name>.sae_patch.safetensors` (`10–64 KiB`, with `format="otoha_sae_patch/1.0"` and `checkpoint_sha256` embedded in `__metadata__`);
  2. Optionally verify via `otoha-runtime infer --sae-patch <patch>` if `otoha-runtime` is installed locally;
  3. Present a concise before/after table (target wins/losses, negative controls, `sanity_100` delta, `edits.json` summary) and the CLI / Studio installation commands:
     ```bash
     # Import and hot-activate (auto-binds to matching OMP model_id + checkpoint_sha256)
     otohactl model patch import ./<patch_name>.sae_patch.safetensors

     # Inspect, switch, disable, or remove per-model patches
     otohactl model patch list
     otohactl model patch use <patch_id>
     otohactl model patch disable
     otohactl model patch remove <patch_id>
     ```
     Or import directly inside **Otoha Studio → 推理引擎 → 神经网络模型（OMP）** under the target model card's **SAE 特征补丁管理器** (`导入 .safetensors 补丁`).
- **For `linear_fold` (fallback) or embedded-patch `.omp`**:
  Export a compliant OMP v2.0 `.omp` (with mandatory `lexicon.olex`), verify with `otoha-runtime check <custom.omp>`, and provide:
  ```bash
  otohactl model import ./<custom_model_id>.omp --switch
  ```

---

## 5. Out-of-Scope Warning (Gradient Fine-Tuning)

Do **not** run gradient fine-tuning unless the user explicitly provides a GPU and hundreds of curated examples and acknowledges the risk of catastrophic forgetting and context-robustness degradation. Even then, gate changes against full `OtohaBench v1.5.1`.
