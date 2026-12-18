/* Otoha Fcitx5 流畅候选框纯 Rust 动效与光栅化引擎 C99 ABI 头文件。
 *
 * 供 frontends/fcitx5-ui (C++20) 静态链接调用；零网络依赖、零异常跨越 FFI。
 * 许可证：GPL-3.0-or-later
 */
#ifndef OTOHA_UI_RENDERER_H
#define OTOHA_UI_RENDERER_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct OtohaUiRenderer OtohaUiRenderer;

typedef enum OtohaUiTheme {
  OTOHA_UI_THEME_DARK = 0,
  OTOHA_UI_THEME_LIGHT = 1,
} OtohaUiTheme;

typedef struct OtohaUiConfig {
  uint8_t theme;            /**< OtohaUiTheme */
  uint8_t reduced_motion;   /**< 1=减弱动态效果（瞬切） */
  float font_size_px;       /**< 逻辑像素字号（默认 17.5，钳制 11.0..=28.0） */
  float scale_factor;       /**< HiDPI 缩放因子（默认 1.0，钳制 0.75..=4.0） */
  uint32_t max_logical_w;   /**< 预编辑/候选窗最大逻辑宽度（0=默认 920px，防长句溢出屏幕） */
} OtohaUiConfig;

typedef struct OtohaUiCandidateInput {
  const char *label_ptr;
  size_t label_len;
  const char *text_ptr;
  size_t text_len;
  const char *comment_ptr;
  size_t comment_len;
  size_t underline_start;   /**< 神经下划线 UTF-8 字节起点 */
  size_t underline_end;     /**< 神经下划线 UTF-8 字节终点（<= start 表示无下划线） */
} OtohaUiCandidateInput;

typedef struct OtohaUiSnapshotInput {
  const char *preedit_ptr;
  size_t preedit_len;
  int32_t preedit_cursor;   /**< 候选窗顶部预编辑光标 UTF-8 字节偏移；<0 表示不绘制光标 */
  const char *aux_up_ptr;
  size_t aux_up_len;
  const char *aux_down_ptr;
  size_t aux_down_len;
  const OtohaUiCandidateInput *candidates;
  size_t candidate_count;
  int32_t cursor_index;     /**< 当前页高亮候选下标；<0 表示无高亮 */
  int32_t page_index;       /**< 当前候选页下标（0 起）；<0 表示未知 */
  uint8_t has_prev_page;
  uint8_t has_next_page;
  uint8_t visible;          /**< 0=隐藏候选窗（进入 75ms 极短淡出） */
} OtohaUiSnapshotInput;

typedef struct OtohaUiFrameMetrics {
  uint32_t logical_w;
  uint32_t logical_h;
  uint32_t buffer_w;        /**< ceil(logical_w * scale_factor) */
  uint32_t buffer_h;        /**< ceil(logical_h * scale_factor) */
  int32_t anchor_offset_x;  /**< 左侧阴影外边距（逻辑像素，用于贴合光标） */
  int32_t anchor_offset_y;  /**< 顶部阴影外边距（逻辑像素） */
  uint8_t visible;          /**< 1=应当显示窗口，0=可隐藏 */
  uint8_t needs_next_frame; /**< 1=动效尚未收敛，需继续请求下一帧 */
} OtohaUiFrameMetrics;

/** 创建渲染器实例（自动初始化系统字体库缓存）。 */
OtohaUiRenderer *otoha_ui_new(void);

/** 销毁渲染器实例（NULL 安全）。 */
void otoha_ui_free(OtohaUiRenderer *ui);

/** 更新视觉与缩放配置（仅在字段变化时触发重新排版）。 */
void otoha_ui_set_config(OtohaUiRenderer *ui, const OtohaUiConfig *cfg);

/** 推送最新候选框快照并推进动效状态机（now_ms 为单调毫秒时钟）。 */
void otoha_ui_update_snapshot(OtohaUiRenderer *ui,
                              const OtohaUiSnapshotInput *snap,
                              uint64_t now_ms);

/** 立即隐藏并清空动效状态（跳过退场淡出，用于挂起切回经典 UI）。 */
void otoha_ui_reset_immediate(OtohaUiRenderer *ui);

/** 测算当前时刻的窗口逻辑尺寸、物理缓冲尺寸及是否还需下一帧。 */
OtohaUiFrameMetrics otoha_ui_measure(OtohaUiRenderer *ui, uint64_t now_ms);

/** 光栅化当前帧并写入预乘 BGRA8888 缓冲（兼容 Wayland WL_SHM_FORMAT_ARGB8888 与 XCB 32-bit）。
 *  返回 true 表示动效仍在进行、需要继续请求下一帧。 */
bool otoha_ui_render_bgra(OtohaUiRenderer *ui,
                          uint64_t now_ms,
                          uint8_t *dst_bgra,
                          uint32_t width,
                          uint32_t height,
                          uint32_t stride_bytes);

/** 命中测试（传入相对于窗口左上角的逻辑像素坐标）：
 *  返回 >= 0 为候选下标，-2 为上一页按钮，-3 为下一页按钮，-1 为未命中。 */
int32_t otoha_ui_hit_test(const OtohaUiRenderer *ui, float logical_x, float logical_y);

/** 更新鼠标悬停目标（取值同 hit_test）；仅当悬停项变化时返回 true 提示后端重绘 1 帧。 */
bool otoha_ui_set_hover(OtohaUiRenderer *ui, int32_t hit_index);

#ifdef __cplusplus
}
#endif

#endif /* OTOHA_UI_RENDERER_H */
