// Scalar replacements for the vectorized MSVC STL helper functions that were
// added after the MSVC 14.37 toolset installed on this machine. The prebuilt
// SpiderMonkey archive shipped by the mozjs_sys crate is compiled with a newer
// MSVC STL and references these extern "C" symbols; linking against the 14.37
// static STL fails with LNK2019 without them.
//
// Signatures and contracts follow microsoft/STL's stl/src/vector_algorithms.cpp
// (Apache-2.0 WITH LLVM-exception). Scalar implementations on purpose: this is
// only a compatibility shim, not a performance path.

#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <thread>

extern "C" {

__declspec(noalias) uint32_t __stdcall __std_min_4u(const void* const _First, const void* const _Last) noexcept {
    const uint32_t* f = static_cast<const uint32_t*>(_First);
    const uint32_t* l = static_cast<const uint32_t*>(_Last);
    uint32_t m = *f;
    for (++f; f < l; ++f) {
        if (*f < m) m = *f;
    }
    return m;
}

__declspec(noalias) int64_t __stdcall __std_min_8i(const void* const _First, const void* const _Last) noexcept {
    const int64_t* f = static_cast<const int64_t*>(_First);
    const int64_t* l = static_cast<const int64_t*>(_Last);
    int64_t m = *f;
    for (++f; f < l; ++f) {
        if (*f < m) m = *f;
    }
    return m;
}

__declspec(noalias) int64_t __stdcall __std_max_8i(const void* const _First, const void* const _Last) noexcept {
    const int64_t* f = static_cast<const int64_t*>(_First);
    const int64_t* l = static_cast<const int64_t*>(_Last);
    int64_t m = *f;
    for (++f; f < l; ++f) {
        if (m < *f) m = *f;
    }
    return m;
}

__declspec(noalias) size_t __stdcall __std_mismatch_1(
    const void* const _First1, const void* const _First2, const size_t _Count) noexcept {
    const uint8_t* a = static_cast<const uint8_t*>(_First1);
    const uint8_t* b = static_cast<const uint8_t*>(_First2);
    for (size_t i = 0; i < _Count; ++i) {
        if (a[i] != b[i]) return i;
    }
    return _Count;
}

__declspec(noalias) size_t __stdcall __std_mismatch_2(
    const void* const _First1, const void* const _First2, const size_t _Count) noexcept {
    const uint16_t* a = static_cast<const uint16_t*>(_First1);
    const uint16_t* b = static_cast<const uint16_t*>(_First2);
    for (size_t i = 0; i < _Count; ++i) {
        if (a[i] != b[i]) return i;
    }
    return _Count;
}

const void* __stdcall __std_search_1(const void* const _First1, const void* const _Last1,
    const void* const _First2, const size_t _Count2) noexcept {
    const uint8_t* f1 = static_cast<const uint8_t*>(_First1);
    const uint8_t* l1 = static_cast<const uint8_t*>(_Last1);
    if (_Count2 == 0) return _First1;
    const size_t n = static_cast<size_t>(l1 - f1);
    if (n < _Count2) return _Last1;
    const uint8_t* f2 = static_cast<const uint8_t*>(_First2);
    for (const uint8_t* p = f1; p + _Count2 <= l1; ++p) {
        if (std::memcmp(p, f2, _Count2) == 0) return p;
    }
    return _Last1;
}

__declspec(noalias) size_t __stdcall __std_find_first_of_trivial_pos_1(const void* const _Haystack,
    const size_t _Haystack_length, const void* const _Needle, const size_t _Needle_length) noexcept {
    bool seen[256] = {};
    const uint8_t* needle = static_cast<const uint8_t*>(_Needle);
    for (size_t i = 0; i < _Needle_length; ++i) seen[needle[i]] = true;
    const uint8_t* hay = static_cast<const uint8_t*>(_Haystack);
    for (size_t i = 0; i < _Haystack_length; ++i) {
        if (seen[hay[i]]) return i;
    }
    return _Haystack_length;
}

const void* __stdcall __std_max_element_d_(const void* const _First, const void* const _Last) noexcept {
    const double* f = static_cast<const double*>(_First);
    const double* l = static_cast<const double*>(_Last);
    const double* best = f;
    for (++f; f < l; ++f) {
        if (*best < *f) best = f;
    }
    return best;
}

const void* __stdcall __std_max_element_d(const void* const _First, const void* const _Last, bool) noexcept {
    return __std_max_element_d_(_First, _Last);
}

void __stdcall _Thrd_sleep_for(unsigned long ms) noexcept {
    std::this_thread::sleep_for(std::chrono::milliseconds(ms));
}

}  // extern "C"
