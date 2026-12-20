#pragma once

#include <cstdint>
#include <string>

namespace humhum_worker {

// Available only to scratch Workers started with an explicit pair of file paths.
bool installScopedFileView(std::wstring original, std::wstring substitute);
std::uint32_t scopedFileReadCount();

} // namespace humhum_worker
