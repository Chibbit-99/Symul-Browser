// Windows x64 CEF 15800 declarations-only audit. All CEF names occur in
// unevaluated expressions; this translation unit has no objects or functions.
// It is not a loader, import library client, bootstrap or callable entry.
#if !defined(_WIN64) || !defined(_MSC_VER) || !defined(_M_X64) || \
    defined(_M_ARM64) || defined(_M_ARM64EC)
#error "Use the native x64 Windows MSVC ABI, not x86, ARM64 or ARM64EC."
#endif

#if !defined(CEF_API_VERSION) || CEF_API_VERSION != 15800
#error "Compile with /DCEF_API_VERSION=15800 against the pinned Windows SDK."
#endif

#include <cstddef>
#include <type_traits>

#include "include/cef_api_hash.h"
#include "include/cef_version.h"
#include "include/capi/cef_app_capi.h"
#include "include/capi/cef_browser_capi.h"
#include "include/capi/cef_browser_process_handler_capi.h"
#include "include/capi/cef_client_capi.h"
#include "include/capi/cef_life_span_handler_capi.h"
#include "include/capi/cef_task_capi.h"
#include "include/capi/views/cef_browser_view_capi.h"
#include "include/capi/views/cef_browser_view_delegate_capi.h"
#include "include/capi/views/cef_button_delegate_capi.h"
#include "include/capi/views/cef_label_button_capi.h"
#include "include/capi/views/cef_panel_capi.h"
#include "include/capi/views/cef_window_capi.h"
#include "include/capi/views/cef_window_delegate_capi.h"
#include "include/internal/cef_string_types.h"

namespace {
static_assert(CEF_VERSION_MAJOR == 158 && CEF_VERSION_MINOR == 0 &&
              CEF_VERSION_PATCH == 6);
static_assert(CEF_API_VERSION_LAST == 15800);
static_assert(sizeof(void*) == 8 && sizeof(std::size_t) == 8 &&
              sizeof(HINSTANCE) == 8 && sizeof(int) == 4);

using Args = cef_main_args_t;
using Settings = cef_settings_t;
using BrowserSettings = cef_browser_settings_t;
using RefCounted = cef_base_ref_counted_t;
using Utf16 = cef_string_utf16_t;
using Utf16Unit = std::remove_pointer_t<decltype(Utf16::str)>;

template <typename T>
concept ExperimentalAxSetting = requires(T& value) { value.ax_viewport_collapse; };

template <typename T>
concept ExperimentalAxMethod = requires(T& value) { value.set_ax_viewport_collapse; };

static_assert(!ExperimentalAxSetting<BrowserSettings>);
static_assert(!ExperimentalAxMethod<cef_browser_host_t>);
static_assert(std::is_same_v<cef_string_t, Utf16> &&
              std::is_integral_v<Utf16Unit> && sizeof(Utf16Unit) == 2);
static_assert(sizeof(Args) == 8 && alignof(Args) == 8 &&
              offsetof(Args, instance) == 0 &&
              std::is_same_v<decltype(Args::instance), HINSTANCE>);
static_assert(sizeof(Settings) == 496 && alignof(Settings) == 8 &&
              offsetof(Settings, size) == 0 &&
              offsetof(Settings, no_sandbox) == 8 &&
              offsetof(Settings, multi_threaded_message_loop) == 88 &&
              offsetof(Settings, command_line_args_disabled) == 100 &&
              offsetof(Settings, root_cache_path) == 128 &&
              offsetof(Settings, resources_dir_path) == 288 &&
              offsetof(Settings, locales_dir_path) == 312);
static_assert(alignof(BrowserSettings) == 8 &&
              offsetof(BrowserSettings, size) == 0 &&
              offsetof(BrowserSettings, chrome_zoom_bubble) == 256);
static_assert(sizeof(Utf16) == 24 && alignof(Utf16) == 8 &&
              offsetof(Utf16, str) == 0 && offsetof(Utf16, length) == 8 &&
              offsetof(Utf16, dtor) == 16);
static_assert(sizeof(RefCounted) == 40 && alignof(RefCounted) == 8 &&
              offsetof(RefCounted, size) == 0 &&
              offsetof(RefCounted, add_ref) == 8 &&
              offsetof(RefCounted, release) == 16);

#define CHECK_EXPORT(symbol, result, ...)                                       \
  static_assert(                                                               \
      std::is_same_v<decltype(&symbol), result(__cdecl*)(__VA_ARGS__)>, #symbol)

// __cdecl and CEF_CALLBACK have the same Microsoft x64 calling convention.
// Asserting the declaration shape here does not mean the named export may be
// imported or called by the future adapter without an admitted runtime.
CHECK_EXPORT(cef_api_hash, const char*, int, int);
CHECK_EXPORT(cef_api_version, int);
CHECK_EXPORT(cef_execute_process, int, const Args*, cef_app_t*, void*);
CHECK_EXPORT(cef_initialize, int, const Args*, const Settings*, cef_app_t*,
             void*);
CHECK_EXPORT(cef_get_exit_code, int);
CHECK_EXPORT(cef_run_message_loop, void);
CHECK_EXPORT(cef_quit_message_loop, void);
CHECK_EXPORT(cef_shutdown, void);
CHECK_EXPORT(cef_currently_on, int, cef_thread_id_t);
CHECK_EXPORT(cef_post_task, int, cef_thread_id_t, cef_task_t*);
CHECK_EXPORT(cef_panel_create, cef_panel_t*, struct _cef_panel_delegate_t*);
CHECK_EXPORT(cef_label_button_create, cef_label_button_t*,
             struct _cef_button_delegate_t*, const cef_string_t*);
CHECK_EXPORT(cef_browser_view_create, cef_browser_view_t*, struct _cef_client_t*,
             const cef_string_t*, const BrowserSettings*,
             struct _cef_dictionary_value_t*, struct _cef_request_context_t*,
             struct _cef_browser_view_delegate_t*);
CHECK_EXPORT(cef_window_create_top_level, cef_window_t*, cef_window_delegate_t*);
CHECK_EXPORT(cef_string_utf8_to_utf16, int, const char*, std::size_t, Utf16*);
CHECK_EXPORT(cef_string_utf16_set, int, const Utf16Unit*, std::size_t, Utf16*, int);
CHECK_EXPORT(cef_string_utf16_clear, void, Utf16*);
#undef CHECK_EXPORT

#define CHECK_CALLBACK(owner, member, result, ...)                            \
  static_assert(                                                              \
      std::is_same_v<decltype(owner::member),                                  \
                     result(CEF_CALLBACK*)(owner*, __VA_ARGS__)>,             \
      #owner "::" #member)

using App = cef_app_t;
using BrowserProcess = cef_browser_process_handler_t;
using WindowDelegate = cef_window_delegate_t;
using TabViewDelegate = cef_browser_view_delegate_t;
using ChooseTabDelegate = cef_button_delegate_t;
using TabClient = cef_client_t;
using LifeSpan = cef_life_span_handler_t;
using CloseTask = cef_task_t;
using BrowserHost = cef_browser_host_t;

// The eight client-allocated callback objects are different from DLL-owned
// BrowserHost. CEF requires their exact declared size, not a chosen prefix.
// These are stable-header cross-checks, not proof the existing Rust crate
// was generated in stable mode.
static_assert(sizeof(App) == 80 && offsetof(App, base) == 0 &&
              offsetof(App, get_browser_process_handler) == 64);
static_assert(sizeof(BrowserProcess) == 96 &&
              offsetof(BrowserProcess, base) == 0 &&
              offsetof(BrowserProcess, on_context_initialized) == 48);
static_assert(sizeof(TabViewDelegate) == 208 &&
              offsetof(TabViewDelegate, base) == 0 &&
              offsetof(TabViewDelegate, get_browser_runtime_style) == 184);
static_assert(sizeof(ChooseTabDelegate) == 144 &&
              offsetof(ChooseTabDelegate, base) == 0 &&
              offsetof(ChooseTabDelegate, on_button_pressed) == 128);
static_assert(sizeof(TabClient) == 200 && offsetof(TabClient, base) == 0 &&
              offsetof(TabClient, get_life_span_handler) == 144 &&
              offsetof(TabClient, get_input_handler) == 192);
static_assert(sizeof(CloseTask) == 48 && offsetof(CloseTask, base) == 0 &&
              offsetof(CloseTask, execute) == 40);
static_assert(std::is_same_v<decltype(App::get_browser_process_handler),
                             BrowserProcess*(CEF_CALLBACK*)(App*)>);
static_assert(std::is_same_v<decltype(BrowserProcess::on_context_initialized),
                             void(CEF_CALLBACK*)(BrowserProcess*)>);
static_assert(std::is_same_v<decltype(TabClient::get_life_span_handler),
                             LifeSpan*(CEF_CALLBACK*)(TabClient*)>);
static_assert(std::is_same_v<decltype(CloseTask::execute),
                             void(CEF_CALLBACK*)(CloseTask*)>);
static_assert(sizeof(WindowDelegate) == 320 &&
              offsetof(WindowDelegate, base) == 0 &&
              offsetof(WindowDelegate, on_window_created) == 128 &&
              offsetof(WindowDelegate, on_window_closing) == 136 &&
              offsetof(WindowDelegate, on_window_destroyed) == 144 &&
              offsetof(WindowDelegate, can_close) == 264);
static_assert(sizeof(LifeSpan) == 88 && offsetof(LifeSpan, base) == 0 &&
              offsetof(LifeSpan, on_after_created) == 64 &&
              offsetof(LifeSpan, do_close) == 72 &&
              offsetof(LifeSpan, on_before_close) == 80);
// Only the used prefix is shared with cef-rs's experimental binding;
// do not assume its experimental tail is present at public API 15800.
static_assert(offsetof(BrowserHost, try_close_browser) == 56 &&
              offsetof(BrowserHost, is_ready_to_be_closed) == 64);

static_assert(std::is_same_v<decltype(TabViewDelegate::get_browser_runtime_style),
                             cef_runtime_style_t(CEF_CALLBACK*)(TabViewDelegate*)>);
CHECK_CALLBACK(ChooseTabDelegate, on_button_pressed, void, struct _cef_button_t*);
CHECK_CALLBACK(WindowDelegate, on_window_created, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, on_window_closing, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, on_window_destroyed, void, cef_window_t*);
CHECK_CALLBACK(WindowDelegate, can_close, int, cef_window_t*);
CHECK_CALLBACK(LifeSpan, on_after_created, void, cef_browser_t*);
CHECK_CALLBACK(LifeSpan, do_close, int, cef_browser_t*);
CHECK_CALLBACK(LifeSpan, on_before_close, void, cef_browser_t*);
static_assert(std::is_same_v<decltype(BrowserHost::try_close_browser),
                             int(CEF_CALLBACK*)(BrowserHost*)>);
static_assert(std::is_same_v<decltype(BrowserHost::is_ready_to_be_closed),
                             int(CEF_CALLBACK*)(BrowserHost*)>);
#undef CHECK_CALLBACK
}  // namespace
