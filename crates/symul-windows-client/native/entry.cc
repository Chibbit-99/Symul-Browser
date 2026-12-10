// Windows x64 entry checks against the pinned CEF SDK, before any CEF call.
#include <windows.h>
#include <bcrypt.h>

#include <array>
#include <cstring>
#include <filesystem>
#include <string>
#include <vector>

#include "include/base/cef_logging.h"
#include "include/cef_sandbox_win.h"
#include "include/cef_version_info.h"
#include "include/internal/cef_types.h"
#include "include/wrapper/cef_certificate_util_win.h"
#include "include/wrapper/cef_library_loader.h"
#include "include/wrapper/cef_util_win.h"
#include "publisher.h"

using Session = int (*)(HINSTANCE, void*, int, const wchar_t*, size_t);

namespace {

constexpr int kRefused = 74;
constexpr char kVersion[] = "158.0.6+g23f1736+chromium-158.0.8127.89";
constexpr char kAbi[] = "289b33a8be8a12a3";
constexpr char kVendorThumbprint[] = "3906F72B1D5FA45A6334A8590495FAEB93347E5B";
#include "runtime_pin.h"
static_assert(sizeof(void*) == 8 && sizeof(wchar_t) == 2);
static_assert(CEF_API_VERSION == 15800);

bool ExactMetadata(const cef_version_info_t& info) {
  return info.size == sizeof(info) && info.cef_version_major == 158 &&
         info.cef_version_minor == 0 && info.cef_version_patch == 6 &&
         info.cef_commit_number == 3748 && info.chrome_version_major == 158 &&
         info.chrome_version_minor == 0 && info.chrome_version_build == 8127 &&
         info.chrome_version_patch == 89 &&
         std::memcmp(info.sandbox_compat_hash, kAbi, sizeof(kAbi)) == 0 &&
         info.installer_error_code == 0 && info.installer_error_message == nullptr;
}

bool EqualPath(const std::wstring& lhs, const std::wstring& rhs) {
  return !lhs.empty() && !rhs.empty() &&
         CompareStringOrdinal(lhs.c_str(), -1, rhs.c_str(), -1, TRUE) == CSTR_EQUAL;
}

bool HasSigner(const std::filesystem::path& path, const char* expected) {
  cef_certificate_util::ThumbprintsInfo signatures;
  return cef_certificate_util::ValidateCodeSigning(path.native(), expected,
                                                  false, signatures);
}

// Keep the selected file immutable and its ordinary parent directories in
// place until CEF has drained. The launcher owns validation of the rest of
// the catalog-covered distribution before starting this process.
class Leases {
 public:
  ~Leases() {
    for (HANDLE handle : handles_) CloseHandle(handle);
  }

  HANDLE Open(const std::filesystem::path& path, bool directory) {
    const DWORD access = directory ? FILE_READ_ATTRIBUTES : GENERIC_READ;
    const DWORD share = directory ? FILE_SHARE_READ | FILE_SHARE_WRITE : FILE_SHARE_READ;
    HANDLE handle = CreateFileW(path.c_str(), access, share, nullptr, OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT | (directory ? FILE_FLAG_BACKUP_SEMANTICS : 0), nullptr);
    if (handle == INVALID_HANDLE_VALUE) return handle;
    FILE_ATTRIBUTE_TAG_INFO attributes{};
    if (!GetFileInformationByHandleEx(handle, FileAttributeTagInfo, &attributes, sizeof(attributes)) ||
        (attributes.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) ||
        ((attributes.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) != directory) {
      CloseHandle(handle);
      return INVALID_HANDLE_VALUE;
    }
    handles_.push_back(handle);
    return handle;
  }

  bool Parents(const std::filesystem::path& leaf) {
    auto parent = leaf.root_path();
    for (const auto& segment : leaf.parent_path().relative_path()) {
      if (segment == L"." || segment == L"..") return false;
      parent /= segment;
      if (Open(parent, true) == INVALID_HANDLE_VALUE) return false;
    }
    return true;
  }

 private:
  std::vector<HANDLE> handles_;
};

bool RuntimeDigestMatches(HANDLE file) {
  BCRYPT_ALG_HANDLE algorithm = nullptr;
  if (BCryptOpenAlgorithmProvider(&algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0)
    return false;
  BCRYPT_HASH_HANDLE hash = nullptr;
  bool valid = BCryptCreateHash(algorithm, &hash, nullptr, 0, nullptr, 0, 0) >= 0;
  std::array<UCHAR, 64 * 1024> buffer{};
  DWORD read = 0;
  while (valid) {
    valid = ReadFile(file, buffer.data(), static_cast<DWORD>(buffer.size()), &read, nullptr) != 0;
    if (!valid || read == 0) break;
    valid = BCryptHashData(hash, buffer.data(), read, 0) >= 0;
  }
  std::array<UCHAR, 32> actual{};
  valid = valid && BCryptFinishHash(hash, actual.data(), static_cast<ULONG>(actual.size()), 0) >= 0;
  if (hash) BCryptDestroyHash(hash);
  BCryptCloseAlgorithmProvider(algorithm, 0);
  return valid && actual == kRuntimeSha256;
}

bool BlockedSwitch(const std::wstring& arg) {
  if (arg.empty() || (arg[0] != L'-' && arg[0] != L'/')) return false;
  const size_t start = arg.starts_with(L"--") ? 2 : 1;
  const auto name = arg.substr(start, arg.find(L'=', start) - start);
  return EqualPath(name, L"no-sandbox") || EqualPath(name, L"disable-gpu-sandbox");
}

}  // namespace

extern "C" size_t symul_cef_browser_settings_size() {
  return sizeof(cef_browser_settings_t);
}

extern "C" int symul_windows_run(HINSTANCE instance, void* sandbox,
                                  cef_version_info_t* info, Session session) {
  if (!instance || !sandbox || !info || !session || !ExactMetadata(*info) ||
      GetModuleHandleW(L"libcef.dll")) return kRefused;
  const std::filesystem::path exe(cef_util::GetModulePath(nullptr));
  if (!exe.is_absolute() || exe.root_name().native().size() != 2 ||
      !EqualPath(exe.filename().native(), L"SymulBrowser.exe")) return kRefused;
  const auto runtime = exe.parent_path() / L"cef" / L"Release";
  const auto expected = runtime / L"libcef.dll";
  const auto args = cef_util::ParseCommandLineArgs(GetCommandLineW());
  for (const auto& arg : args) {
    if (BlockedSwitch(arg)) return kRefused;
  }
  const auto type = cef_util::GetCommandLineValue(args, L"type");
  const auto child_path = cef_util::GetCommandLineValue(args, switches::kLibcefPathW);
  const bool child = !type.empty();
  auto version = *info;
  // The sandbox bootstrap resolves managed metadata in the browser only.
  // The child still checks the whole version, ABI and loaded module path.
  version.libcef_version_full = kVersion;
  Leases leases;
  CefScopedLibraryLoader loader;
  {
    cef::logging::ScopedEarlySupport early({});
    if (child) {
      // Mirror the official loader's parser and require the browser's exact
      // absolute path before handing off to it. No adjacent-DLL fallback.
      if (!EqualPath(child_path, expected.native()) ||
          !loader.LoadInSubProcessAssert(&version)) return kRefused;
    } else {
      if (!child_path.empty() || !info->libcef_is_bundled || !info->libcef_path ||
          !info->libcef_version_full || std::strcmp(info->libcef_version_full, kVersion) != 0 ||
          !EqualPath(info->libcef_path, expected.native()) || !leases.Parents(expected))
        return kRefused;
      const auto elf = exe.parent_path() / L"chrome_elf.dll";
      const auto client = exe.parent_path() / L"SymulBrowser.dll";
      auto* elf_module = GetModuleHandleW(L"chrome_elf.dll");
      HMODULE client_module = nullptr;
      if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                              GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                              reinterpret_cast<LPCWSTR>(&symul_windows_run), &client_module) ||
          !elf_module || !EqualPath(cef_util::GetModulePath(elf_module), elf.native()) ||
          !EqualPath(cef_util::GetModulePath(client_module), client.native())) return kRefused;
      for (const auto& path : {exe, elf, client}) {
        if (leases.Open(path, false) == INVALID_HANDLE_VALUE ||
            !HasSigner(path, kPublisherThumbprint)) return kRefused;
      }
      HANDLE lib = leases.Open(expected, false);
      if (lib == INVALID_HANDLE_VALUE || !RuntimeDigestMatches(lib) ||
          !loader.LoadInMainAssert(expected.c_str(), kVendorThumbprint, false, &version))
        return kRefused;
    }
  }
  auto* loaded = GetModuleHandleW(L"libcef.dll");
  if (!loaded || !EqualPath(cef_util::GetModulePath(loaded), expected.native())) return kRefused;
  return session(instance, sandbox, child ? 1 : 0, runtime.c_str(), runtime.native().size());
}
