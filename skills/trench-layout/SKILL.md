---
name: trench-layout
description: Web UI（HTML / CSS / Tailwind / React / Vue 等）の新規実装・スタイル変更・レスポンシブ調整時に使用します。新規画面構築時はゼロプローズ規制コンポーネント合成（trench_catalog / trench_compose）により生HTML生成Slopを根絶し、既存UI編集時は7次元空間評価ベクトル（trench_evaluate / trench check --json）と差分検証（trench_diff）を用いた最大3反復の決定論的ループにより視覚的レイアウト崩れを解消します。
---

# Trench 空間レイアウト自律検証・修正プロトコル（`trench-layout`）

Web UI コンポーネントやページを作成・編集した際は、目視推測で作業を完了せず、本スキルの **決定論的 4 ステップ自律修正ループ** を実行して空間幾何品質を保証してから完了報告を行ってください。

## 対象ビューポートと合格基準（Quality Gate）

Trench は以下の標準 3 ビューポートを同時計測し、7 次元評価ベクトル（各 `0.00`〜`1.00`）および空間違反リスト（`SpatialFault`）を算出します。

- **標準 3 ビューポート**: Desktop `1280x800` / Tablet `768x1024` / Mobile `390x844`
- **品質ゲート通過条件**:
  1. `vector.collision_free == 1.00`（不正な要素重なり・`overflow` 文字切れがゼロであること）
  2. `overall >= 0.85`（`.trench.toml` に `min_overall_score` の指定がある場合はその閾値以上）
  3. `severity == "error"` の `SpatialFault` が `0` 件であること
  4. 修正後の差分検証において `has_regression == false` であること

---

## 新規 UI 構築時のゼロプローズ規制コンポーネント合成（`trench_catalog` / `trench_compose`）

新規の静的画面・管理コンソール・ダッシュボード・フォーム等を構築する際は、生 HTML / CSS をフリーハンド生成してレイアウト崩れ（UI Slop）を起こすのではなく、事前校正済みの規制コンポーネントカタログと UX タグ合成を優先してください。

1. **カタログ検索（`trench_catalog` / `trench catalog --tag <tag>`）**:
   求められる世界観・UX テーマ（`pop`・`seamless`・`editorial`・`dense-ops`・`civic-jp`・`soft-rounded`・`architectural`・`terminal-tui`・`retro-arcade` 等）でスタイルパックと 12 種の規制コンポーネント（`top_nav`、`notice_banner`、`hero_header`、`filter_bar`、`kpi_grid`、`feature_grid`、`record_list`、`data_table`、`form_section`、`key_value_panel`、`step_timeline`、`callout_footer`）を検索します。
2. **型付きスロット JSON による決定論的合成と実機検証（`trench_compose` / `trench compose --verify`）**:
   `raw_html` やインライン `style` を一切書かず、`sections: [{ component, slots }]`（および必要に応じた `custom_pack` トークン規制オーバーライド）のみを渡して `verify: true`（CLI では `--verify`）で合成・Headless Chromium 3 ビューポート検証を一括実行します。カスタムトークンは WCAG 2.1 AA コントラスト比 `4.5:1` 以上・`4px` 基準グリッド・最小ヒット領域 `44px` の規制バリデータを自動通過したものだけが適用されます。

---

## 決定論的 4 ステップ自律修正ループ（既存 UI / カスタム実装の検証・修正）

### Step 1: 空間スナップショット計測の実行（`trench_evaluate` / `trench check --json`）

描画対象（起動中のローカル開発サーバー URL 例: `http://localhost:3000`、または静的 HTML ファイルパス）に対して計測を実行します。

- **MCP 接続時（推奨）**:
  `trench_evaluate` ツールを対象 URL または HTML ファイルパスに対して呼び出し、`overall`・7 次元 `vector`・`faults`（およびセッション内の直前スナップショット）を取得します。
- **CLI フォールバック時**:
  MCP ツールが利用できない環境では、シェルから以下のコマンドを実行してベースライン JSON を保存します。
  ```bash
  trench check <url-or-html-path> --json --out /tmp/trench-before.json
  ```

### Step 2: 品質ゲート判定と対象セレクタの優先順位特定

計測結果を確認し、**`vector.collision_free < 1.0` または `overall < 0.85`**（あるいは `severity: "error"` の違反が存在する）場合は修正フェーズへ進みます。すでに全条件を満たしている場合はループを終了します。

修正対象は以下の順序で特定してください。

1. `faults` を **`severity: "error"` → `"warn"`** の順（同一重要度内では最もスコアの低いボトルネック次元を優先）で走査します。
2. 各 Fault に含まれる逆引き安定 CSS セレクタ `targets`（例: `[data-testid="hero-cta"]`、`#billing-form`、`section.pricing > div.card:nth-of-type(2)`）、発生 `viewport`、`metric`、`actual` / `expected` のピクセル差分、および `hint` を読み取り、ソースコード上の該当コンポーネント・スタイル定義を特定します。

### Step 3: 7 次元別 CSS 処方箋に基づく根本修正

特定ビューポートだけを場当たり的なマジックナンバーで押し込むのではなく、以下の **7 次元別 CSS 処方箋** に従ってレイアウト構造を修正してください。

#### 1. `collision_free`（非干渉・非切断）
- **主な検出メトリクス**: `overlap_area_px2` / `overflow_x_px` / `overflow_y_px` / `text_clip_px`
- **処方箋**:
  - 安易な `position: absolute`・負のマージン・固定高さ（`height: ...px`）を廃止し、`display: flex` または `display: grid` と `gap`、`min-height` による通常フロー配置へ置き換えます。
  - Flex / Grid 子要素のはみ出しには `min-width: 0` と `flex-wrap: wrap` を付与し、長文テキストには `overflow-wrap: anywhere`（単一行省略が意図される箇所のみ `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`）を設定して `overflow: hidden` / `clip` コンテナでの文字切れを解消します。

#### 2. `alignment`（軸整列度）
- **主な検出メトリクス**: `left_edge_delta_px` / `right_edge_delta_px` / `center_x_delta_px` / `baseline_delta_px` / `top_edge_delta_px`
- **処方箋**:
  - 見出し・本文・カード群で `1〜8px` の微小な左端／右端ズレが生じている場合、親コンテナの `padding-inline` を統一し、子要素側の個別 `margin-left` / `padding-left` を除去します。
  - 横並びのヘッダ・ツールバー・フォーム行では、個別要素への `margin-top` 微調整を避け、親要素の `align-items: center` または `align-items: baseline` と `box-sizing: border-box` で軸を揃えます。

#### 3. `rhythm_consistency`（余白・グリッド一貫性）
- **主な検出メトリクス**: `grid_off_px` / `sibling_gap_variance_px` / `padding_asymmetry_px`
- **処方箋**:
  - `padding`・`margin`・`gap` を基準グリッド（`4px` / `8px` 刻み：`4, 8, 12, 16, 24, 32, 48, 64px`）のデザイントークンに統一します。
  - 兄弟要素間の不均一な個別 `margin-bottom` / `margin-right` を削除して親の `gap` に一本化し、カード内余白は `padding-inline`・`padding-block` を対称に保ちます。

#### 4. `visual_hierarchy`（視覚的階層性）
- **主な検出メトリクス**: `heading_inversion` / `jump_ratio` / `saliency_inversion`
- **処方箋**:
  - `h1 > h2 > h3 > 本文 > 補助キャプション` の順で `font-size`・`font-weight`・文字コントラストが単調減少するよう階層を整えます。
  - 主要見出しと本文のジャンプ率（目安 `1.25` 倍以上）を確保し、プライマリ CTA ボタンがセカンダリ操作や装飾要素より高い視覚的顕著度を持つよう背景色とウェイトを調整します。

#### 5. `density_balance`（密度・重心バランス）
- **主な検出メトリクス**: `center_of_mass_offset` / `quadrant_imbalance` / `crowding_ratio`
- **処方箋**:
  - コンテンツが片側や上端に偏っている場合は、メインラッパーに `max-width` と `margin-inline: auto` を適用して視覚的重心を中央へ整えます。
  - 過密クラスタにはセクション間の `padding-block`（`32px`〜`64px`）とカードグリッド `grid-template-columns: repeat(auto-fit, minmax(280px, 1fr))` を導入し、余白と要素占有率のバランスを回復します。

#### 6. `legibility_affordance`（可読性・操作ヒット領域）
- **主な検出メトリクス**: `contrast_ratio` / `line_width_px` / `hit_target_min_px` / `target_gap_px`
- **処方箋**:
  - **コントラスト比**: 半透明背景の alpha 合成後の実効背景色に対し、通常テキストで **WCAG 2.1 AA `4.5:1` 以上**、大型テキスト（`24px` 以上、または `18.66px` 以上かつ `font-weight: 700` 以上）で **`3.0:1` 以上** の明度差を確保します。
  - **最適行長・縦落ち防止**: 1 行幅が `820px` を超える本文には `max-width: 65ch`（または `720px` 程度）を設定します。逆に横幅 `56px` 未満に潰れて複数行に縦落ちしている要素には `min-width`・`flex-shrink: 0`・`white-space: nowrap` を付与します。
  - **最小ヒット領域と間隔**: `button`・`a`・`input`・`[role="button"]` 等の操作要素は、モバイル幅（`< 500px`）で最小辺 **`40px` 以上**（推奨 `44px`）、デスクトップ幅で **`24px` 以上** を確保し、隣接する操作要素同士の間隔を **`4px` 以上**（推奨 `gap: 8px`）空けます。

#### 7. `responsive_stability`（レスポンシブ安定性）
- **主な検出メトリクス**: `horizontal_overflow_px` / `dropped_element` / `order_inversion`
- **処方箋**:
  - 固定ピクセル幅（例: `width: 960px`）を `width: 100%; max-width: 960px` に改め、モバイル幅（`390x844`）やタブレット幅（`768x1024`）での水平スクロール発生（`doc_scroll_width > viewport.width`）を根絶します。
  - ブレークポイント（`@media (max-width: 768px)` 等）で多段カラムを 1 カラムまたは折り返しへ遷移させ、モバイルでの主要要素の面積ゼロ脱落や DOM 順と視覚順序の逆転を防ぎます。

### Step 4: 差分退行検証と停止条件（`trench_diff` / 最大 3 反復）

CSS 修正を反映した後、必ず差分検証を実行します。

- **MCP 接続時**:
  `trench_diff` ツールを呼び出し、修正前スナップショットからの `overall_delta`・`dimension_deltas`・`resolved_faults`・`new_faults`・`has_regression` を確認します。
- **CLI フォールバック時**:
  ```bash
  trench diff /tmp/trench-before.json <url-or-html-path> --json
  ```

**完了判定と最大反復数の厳守**:
1. **`has_regression == false`**（新規 Fault の発生がなく `overall` の退行がないこと）かつ **`vector.collision_free == 1.0`・`overall >= 0.85`** を満たした時点でループを完了し、改善前後のスコア差分と解消した Fault を簡潔に報告します。
2. あるビューポート向けの修正が別ビューポートで退行（`has_regression == true`）を引き起こした場合は、該当変更を見直してメディアクエリまたは流体レイアウトで両立させます。
3. **停止条件（最大 3 反復）**: 自律修正ループは **最大 3 反復まで** とします。3 回反復してもデザイン要件上のトレードオフ等で `warn` が残存する場合は無限ループに入らず停止し、到達した 7 次元スコア・解消済み項目・残存課題と推奨対応をユーザーへ明確に報告してください。

---

## MCP 設定テンプレート参照

主要コーディングエージェントへの MCP サーバー導入には、リポジトリ同梱の設定テンプレート（`npx -y trench-mcp` 使用）をそのまま利用できます。

- Claude Code（`.mcp.json`）: `examples/mcp-configs/claude-code.json`
- Gemini CLI（`.gemini/settings.json`）: `examples/mcp-configs/gemini-cli.json`
- Cursor（`.cursor/mcp.json`）: `examples/mcp-configs/cursor.json`
