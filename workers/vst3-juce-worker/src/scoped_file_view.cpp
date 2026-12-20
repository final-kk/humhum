#include "scoped_file_view.hpp"

#include <MinHook.h>
#include <winternl.h>
#include <atomic>
#include <string_view>

namespace humhum_worker {
namespace {

constexpr std::wstring_view extendedPrefix = LR"(\\?\)";
constexpr std::wstring_view nativePrefix = LR"(\??\)";
constexpr NTSTATUS accessDenied = static_cast<NTSTATUS>(0xC0000022UL);

std::wstring originalPath;
std::wstring substitutePath;
std::atomic<std::uint32_t> readCount{0U};
decltype(&NtCreateFile) createFile = nullptr;

std::wstring_view drivePath(std::wstring_view path) {
    if (path.starts_with(extendedPrefix)) {
        path.remove_prefix(extendedPrefix.size());
    }
    if (path.size() < 3 || path[1] != L':' || path[2] != L'\\') {
        return {};
    }
    return path;
}

bool matchesView(const OBJECT_ATTRIBUTES* attributes) {
    if (attributes == nullptr || attributes->RootDirectory != nullptr
        || attributes->ObjectName == nullptr || attributes->ObjectName->Buffer == nullptr) {
        return false;
    }
    const auto& name = *attributes->ObjectName;
    const auto length = name.Length / sizeof(wchar_t);
    return length == originalPath.size()
           && CompareStringOrdinal(name.Buffer, static_cast<int>(length), originalPath.data(),
                                   static_cast<int>(originalPath.size()), TRUE) == CSTR_EQUAL;
}

NTSTATUS NTAPI createViewedFile(PHANDLE file, ACCESS_MASK access, POBJECT_ATTRIBUTES attributes,
                                PIO_STATUS_BLOCK status, PLARGE_INTEGER allocation, ULONG flags,
                                ULONG share, ULONG disposition, ULONG options, PVOID ea, ULONG length) {
    if (!matchesView(attributes)) {
        return createFile(file, access, attributes, status, allocation, flags, share,
                          disposition, options, ea, length);
    }

    constexpr ACCESS_MASK allowed = GENERIC_READ | SYNCHRONIZE | READ_CONTROL | FILE_READ_DATA
        | FILE_READ_ATTRIBUTES | FILE_READ_EA | FILE_EXECUTE;
    if ((access & ~allowed) != 0 || disposition != FILE_OPEN || (options & FILE_DELETE_ON_CLOSE) != 0) {
        return accessDenied;
    }

    UNICODE_STRING path {};
    path.Buffer = substitutePath.data();
    path.Length = static_cast<USHORT>(substitutePath.size() * sizeof(wchar_t));
    path.MaximumLength = path.Length;
    auto scopedAttributes = *attributes;
    scopedAttributes.ObjectName = &path;
    const auto result = createFile(file, access, &scopedAttributes, status, allocation, flags,
                                   share, disposition, options, ea, length);
    if (NT_SUCCESS(result) && (access & (GENERIC_READ | FILE_READ_DATA)) != 0) {
        readCount.fetch_add(1, std::memory_order_relaxed);
    }
    return result;
}

} // namespace

bool installScopedFileView(std::wstring original, std::wstring substitute) {
    const auto from = drivePath(original);
    const auto to = drivePath(substitute);
    constexpr std::size_t maxPathCharacters = 32767;
    if (from.empty() || to.empty() || from.size() + nativePrefix.size() > maxPathCharacters
        || to.size() + nativePrefix.size() > maxPathCharacters) {
        return false;
    }
    const auto substituteAttributes = GetFileAttributesW(substitute.c_str());
    if (substituteAttributes == INVALID_FILE_ATTRIBUTES
        || (substituteAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        return false;
    }
    originalPath = std::wstring(nativePrefix).append(from);
    substitutePath = std::wstring(nativePrefix).append(to);
    if (CompareStringOrdinal(originalPath.c_str(), -1, substitutePath.c_str(), -1, TRUE) == CSTR_EQUAL
        || MH_Initialize() != MH_OK) {
        return false;
    }

    LPVOID target = nullptr;
    return MH_CreateHookApiEx(L"ntdll.dll", "NtCreateFile", reinterpret_cast<LPVOID>(createViewedFile),
                              reinterpret_cast<LPVOID*>(&createFile), &target) == MH_OK
           && MH_EnableHook(target) == MH_OK;
}

std::uint32_t scopedFileReadCount() {
    return readCount.load(std::memory_order_relaxed);
}

} // namespace humhum_worker
