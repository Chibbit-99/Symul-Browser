// Inert Windows ABI/link witness. It never constructs or invokes a CEF loader.
#if !defined(_WIN64) || !defined(_M_X64)
#error This contract is for the pinned Windows x64 MSVC ABI only.
#endif

#include <cstddef>
#include <type_traits>

#include "include/cef_version_info.h"
#include "include/wrapper/cef_library_loader.h"

#if defined(SYMUL_CEF_DECLARATION_ONLY)
// This object is compiled to type-check the exported prototype, never linked.
#include "include/cef_sandbox_win.h"
#endif

namespace {

constexpr char kSandboxAbi[] = "289b33a8be8a12a3";
constexpr char kWindowsApiHash[] = "30117326d4dc19db39e31a890ef52c85b8680e76";

template <std::size_t A, std::size_t B>
constexpr bool Matches(const char (&actual)[A], const char (&expected)[B]) {
  if constexpr (A != B)
    return false;
  for (std::size_t i = 0; i < A; ++i) {
    if (actual[i] != expected[i])
      return false;
  }
  return true;
}

static_assert(sizeof(void*) == 8 && sizeof(wchar_t) == 2);
static_assert(CEF_API_VERSION == 15800);
static_assert(CEF_VERSION_MAJOR == 158 && CEF_VERSION_MINOR == 0 &&
              CEF_VERSION_PATCH == 6);
static_assert(CHROME_VERSION_MAJOR == 158 && CHROME_VERSION_MINOR == 0 &&
              CHROME_VERSION_BUILD == 8127 && CHROME_VERSION_PATCH == 89);
static_assert(Matches(CEF_SANDBOX_COMPAT_HASH, kSandboxAbi));
static_assert(Matches(CEF_API_HASH_PLATFORM, kWindowsApiHash));
static_assert(std::is_standard_layout_v<cef_version_info_t>);
static_assert(offsetof(cef_version_info_t, size) == 0);
static_assert(sizeof(cef_version_info_t::sandbox_compat_hash) == sizeof(kSandboxAbi));
static_assert(CEF_VERSION_INFO_SIZE_WITH_SANDBOX_HASH <
              CEF_VERSION_INFO_SIZE_WITH_INSTALLER_ERROR);
static_assert(CEF_VERSION_INFO_SIZE_WITH_INSTALLER_ERROR <= sizeof(cef_version_info_t));
static_assert(std::is_same_v<decltype(cef_version_info_t::libcef_path), const wchar_t*>);
static_assert(std::is_same_v<decltype(cef_version_info_t::libcef_version_full), const char*>);

#if defined(SYMUL_CEF_DECLARATION_ONLY)
using BootstrapEntry = int (*)(HINSTANCE, LPWSTR, int, void*, cef_version_info_t*);
static_assert(std::is_same_v<decltype(&RunWinMain), BootstrapEntry>);
#endif

using MainMethod =
    bool (CefScopedLibraryLoader::*)(const wchar_t*, const char*, bool, cef_version_info_t*);
using ChildMethod = bool (CefScopedLibraryLoader::*)(cef_version_info_t*);
static_assert(std::is_same_v<decltype(&CefScopedLibraryLoader::LoadInMainAssert), MainMethod>);
static_assert(std::is_same_v<decltype(&CefScopedLibraryLoader::LoadInSubProcessAssert), ChildMethod>);

enum class MetadataWitness {
  kNull,
  kShort,
  kLayoutMismatch,
  kVersionMismatch,
  kSandboxMismatch,
  kInstallerError,
  kNotManaged,
  kMissingPointers,
  kShapeOnlyNotTrusted,
};

// The readable size is independently known only for these owned fixtures. This
// check does not certify a raw pointer supplied by some other process or module.
// No pointed-to string is read, retained or treated as a trusted path.
constexpr MetadataWitness ShapeOfManagedFixture(const cef_version_info_t* info,
                                                 std::size_t readable) {
  if (!info)
    return MetadataWitness::kNull;
  if (readable < sizeof(info->size))
    return MetadataWitness::kShort;
  if (info->size < CEF_VERSION_INFO_SIZE_WITH_INSTALLER_ERROR ||
      info->size > readable)
    return MetadataWitness::kShort;
  if (info->size != sizeof(cef_version_info_t))
    return MetadataWitness::kLayoutMismatch;
  if (info->cef_version_major != CEF_VERSION_MAJOR ||
      info->cef_version_minor != CEF_VERSION_MINOR ||
      info->cef_version_patch != CEF_VERSION_PATCH ||
      info->cef_commit_number != CEF_COMMIT_NUMBER ||
      info->chrome_version_major != CHROME_VERSION_MAJOR ||
      info->chrome_version_minor != CHROME_VERSION_MINOR ||
      info->chrome_version_build != CHROME_VERSION_BUILD ||
      info->chrome_version_patch != CHROME_VERSION_PATCH)
    return MetadataWitness::kVersionMismatch;
  if (!Matches(info->sandbox_compat_hash, kSandboxAbi))
    return MetadataWitness::kSandboxMismatch;
  if (info->installer_error_code != 0 || info->installer_error_message != nullptr)
    return MetadataWitness::kInstallerError;
  if (info->libcef_is_bundled != 0)
    return MetadataWitness::kNotManaged;
  if (info->libcef_path == nullptr || info->libcef_version_full == nullptr)
    return MetadataWitness::kMissingPointers;
  return MetadataWitness::kShapeOnlyNotTrusted;
}

constexpr cef_version_info_t ShapeFixture() {
  cef_version_info_t info{};
  info.size = sizeof(info);
  info.cef_version_major = CEF_VERSION_MAJOR;
  info.cef_version_minor = CEF_VERSION_MINOR;
  info.cef_version_patch = CEF_VERSION_PATCH;
  info.cef_commit_number = CEF_COMMIT_NUMBER;
  info.chrome_version_major = CHROME_VERSION_MAJOR;
  info.chrome_version_minor = CHROME_VERSION_MINOR;
  info.chrome_version_build = CHROME_VERSION_BUILD;
  info.chrome_version_patch = CHROME_VERSION_PATCH;
  for (std::size_t i = 0; i < sizeof(kSandboxAbi); ++i)
    info.sandbox_compat_hash[i] = kSandboxAbi[i];
  // The metadata shape permits non-null pointers; neither string is accepted
  // as truth, even in the positive fixture.
  info.libcef_path = L"not a runtime path";
  info.libcef_version_full = "not an authenticated version";
  return info;
}

constexpr bool FixturesAreFailClosed() {
  const auto base = ShapeFixture();
  if (ShapeOfManagedFixture(nullptr, 0) != MetadataWitness::kNull ||
      ShapeOfManagedFixture(&base, 0) != MetadataWitness::kShort ||
      ShapeOfManagedFixture(&base, sizeof(base) - 1) != MetadataWitness::kShort ||
      ShapeOfManagedFixture(&base, sizeof(base)) != MetadataWitness::kShapeOnlyNotTrusted)
    return false;

  auto item = base;
  item.size = CEF_VERSION_INFO_SIZE_WITH_SANDBOX_HASH;
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kShort)
    return false;
  item = base;
  item.size = sizeof(item) + 1;
  if (ShapeOfManagedFixture(&item, sizeof(item) + 1) != MetadataWitness::kLayoutMismatch)
    return false;
  item = base;
  ++item.chrome_version_build;
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kVersionMismatch)
    return false;
  item = base;
  item.sandbox_compat_hash[sizeof(kSandboxAbi) - 1] = 'X';
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kSandboxMismatch)
    return false;
  item = base;
  item.installer_error_code = 108;
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kInstallerError)
    return false;
  item = base;
  item.installer_error_message = "unexpected diagnostic on success";
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kInstallerError)
    return false;
  item = base;
  item.libcef_is_bundled = 1;
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kNotManaged)
    return false;
  item = base;
  item.libcef_path = nullptr;
  if (ShapeOfManagedFixture(&item, sizeof(item)) != MetadataWitness::kMissingPointers)
    return false;
  item = base;
  item.libcef_version_full = nullptr;
  return ShapeOfManagedFixture(&item, sizeof(item)) == MetadataWitness::kMissingPointers;
}

static_assert(FixturesAreFailClosed());

}  // namespace

#if !defined(SYMUL_CEF_DECLARATION_ONLY)
extern "C" {
// MSVC /INCLUDE keeps the data references at final link. No dllexport,
// constructor, callable resolver, TLS, or initializer code is provided here.
// These addresses are only linker evidence for the maintained wrapper methods.
constinit MainMethod symul_cef_contract_anchor_main =
    &CefScopedLibraryLoader::LoadInMainAssert;
constinit ChildMethod symul_cef_contract_anchor_child =
    &CefScopedLibraryLoader::LoadInSubProcessAssert;
}
#endif
