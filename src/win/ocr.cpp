// Native Windows WinRT offline OCR bridge (Windows.Media.Ocr).
// Compiled only on Windows via build.rs (C++20 / C++/WinRT).

#include <windows.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Globalization.h>
#include <winrt/Windows.Graphics.Imaging.h>
#include <winrt/Windows.Media.Ocr.h>
#include <winrt/Windows.Storage.Streams.h>

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

using namespace winrt;
using namespace winrt::Windows::Globalization;
using namespace winrt::Windows::Graphics::Imaging;
using namespace winrt::Windows::Media::Ocr;
using namespace winrt::Windows::Storage::Streams;

namespace {

std::string wide_to_utf8(const wchar_t* data, int len) {
    if (!data || len <= 0) {
        return {};
    }
    int needed = WideCharToMultiByte(CP_UTF8, 0, data, len, nullptr, 0, nullptr, nullptr);
    if (needed <= 0) {
        return {};
    }
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(CP_UTF8, 0, data, len, out.data(), needed, nullptr, nullptr);
    return out;
}

std::string hstring_to_utf8(const winrt::hstring& s) {
    return wide_to_utf8(s.c_str(), static_cast<int>(s.size()));
}

void append_json_string(std::string& out, const std::string& s) {
    out.push_back('"');
    for (unsigned char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned int>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    out.push_back('"');
}

char* dup_cstr(const std::string& s) {
    char* p = static_cast<char*>(std::malloc(s.size() + 1));
    if (p) {
        std::memcpy(p, s.data(), s.size());
        p[s.size()] = '\0';
    }
    return p;
}

OcrEngine create_best_engine() {
    if (auto engine = OcrEngine::TryCreateFromUserProfileLanguages()) {
        return engine;
    }
    auto langs = OcrEngine::AvailableRecognizerLanguages();
    Language fallback{ nullptr };
    for (const auto& lang : langs) {
        std::string tag = hstring_to_utf8(lang.LanguageTag());
        if (tag.rfind("zh-Hans", 0) == 0 || tag.rfind("zh-CN", 0) == 0) {
            if (auto engine = OcrEngine::TryCreateFromLanguage(lang)) {
                return engine;
            }
        }
        if (!fallback && (tag.rfind("zh", 0) == 0 || tag.rfind("en", 0) == 0)) {
            fallback = lang;
        }
    }
    if (fallback) {
        if (auto engine = OcrEngine::TryCreateFromLanguage(fallback)) {
            return engine;
        }
    }
    for (const auto& lang : langs) {
        if (auto engine = OcrEngine::TryCreateFromLanguage(lang)) {
            return engine;
        }
    }
    return nullptr;
}

} // namespace

extern "C" uint32_t zheye_win_ocr_max_dimension() {
    try {
        try {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
        } catch (const winrt::hresult_error&) {
            // Already initialized on this thread with a different apartment model; safe to proceed.
        }
        uint32_t dim = OcrEngine::MaxImageDimension();
        return dim > 0 ? dim : 4096;
    } catch (...) {
        return 4096;
    }
}

// Returns 1 when the system has a Chinese OCR language pack installed (used by tests to
// decide whether CJK recognition can be asserted; English-only CI runners lack it).
extern "C" int zheye_win_ocr_has_cjk() {
    try {
        try {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
        } catch (const winrt::hresult_error&) {
            // Apartment already initialized on this thread.
        }
        for (const auto& lang : OcrEngine::AvailableRecognizerLanguages()) {
            std::string tag = hstring_to_utf8(lang.LanguageTag());
            if (tag.rfind("zh", 0) == 0) {
                return 1;
            }
        }
        return 0;
    } catch (...) {
        return 0;
    }
}

extern "C" int zheye_win_ocr_rgba(
    const uint8_t* rgba,
    uint32_t width,
    uint32_t height,
    char** out_json,
    char** out_error
) {
    if (out_json) *out_json = nullptr;
    if (out_error) *out_error = nullptr;
    if (!rgba || width == 0 || height == 0) {
        if (out_error) *out_error = dup_cstr("图片尺寸无效");
        return -1;
    }

    try {
        try {
            winrt::init_apartment(winrt::apartment_type::multi_threaded);
        } catch (const winrt::hresult_error&) {
            // Apartment already initialized on this thread.
        }

        OcrEngine engine = create_best_engine();
        if (!engine) {
            if (out_error) {
                *out_error = dup_cstr(
                    "系统未安装离线文字识别语言包，可在 Windows「设置 → 时间和语言 → 语言」中安装。"
                );
            }
            return -2;
        }

        const size_t pixel_count = static_cast<size_t>(width) * static_cast<size_t>(height);
        const size_t byte_count = pixel_count * 4;
        std::vector<uint8_t> bgra(byte_count);
        for (size_t i = 0; i < pixel_count; ++i) {
            const uint8_t r = rgba[i * 4 + 0];
            const uint8_t g = rgba[i * 4 + 1];
            const uint8_t b = rgba[i * 4 + 2];
            const uint8_t a = rgba[i * 4 + 3];
            // Composite onto white so semi-transparent glyphs are always crisp for OCR.
            if (a == 255) {
                bgra[i * 4 + 0] = b;
                bgra[i * 4 + 1] = g;
                bgra[i * 4 + 2] = r;
                bgra[i * 4 + 3] = 255;
            } else {
                const uint32_t inv = 255 - a;
                bgra[i * 4 + 0] = static_cast<uint8_t>((static_cast<uint32_t>(b) * a + 255 * inv) / 255);
                bgra[i * 4 + 1] = static_cast<uint8_t>((static_cast<uint32_t>(g) * a + 255 * inv) / 255);
                bgra[i * 4 + 2] = static_cast<uint8_t>((static_cast<uint32_t>(r) * a + 255 * inv) / 255);
                bgra[i * 4 + 3] = 255;
            }
        }

        DataWriter writer;
        writer.WriteBytes(bgra);
        IBuffer buffer = writer.DetachBuffer();

        SoftwareBitmap bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            buffer,
            BitmapPixelFormat::Bgra8,
            static_cast<int32_t>(width),
            static_cast<int32_t>(height),
            BitmapAlphaMode::Premultiplied
        );

        OcrResult result = engine.RecognizeAsync(bitmap).get();

        std::string json;
        json.reserve(4096);
        json += "{\"lines\":[";
        bool first_line = true;
        for (const auto& line : result.Lines()) {
            if (!first_line) json.push_back(',');
            first_line = false;
            json += "{\"text\":";
            append_json_string(json, hstring_to_utf8(line.Text()));
            json += ",\"words\":[";
            bool first_word = true;
            for (const auto& word : line.Words()) {
                auto r = word.BoundingRect();
                if (r.Width <= 0.0f || r.Height <= 0.0f) continue;
                if (!first_word) json.push_back(',');
                first_word = false;
                json += "{\"text\":";
                append_json_string(json, hstring_to_utf8(word.Text()));
                char num_buf[128];
                std::snprintf(
                    num_buf,
                    sizeof(num_buf),
                    ",\"x\":%.2f,\"y\":%.2f,\"w\":%.2f,\"h\":%.2f}",
                    static_cast<double>(r.X),
                    static_cast<double>(r.Y),
                    static_cast<double>(r.Width),
                    static_cast<double>(r.Height)
                );
                json += num_buf;
            }
            json += "]}";
        }
        json += "]}";

        if (out_json) *out_json = dup_cstr(json);
        return 0;
    } catch (const winrt::hresult_error& e) {
        std::string msg = "本地文字识别失败：" + hstring_to_utf8(e.message());
        if (out_error) *out_error = dup_cstr(msg);
        return -3;
    } catch (...) {
        if (out_error) *out_error = dup_cstr("本地文字识别发生未知异常");
        return -4;
    }
}

extern "C" void zheye_win_ocr_free(char* ptr) {
    std::free(ptr);
}
