#include <jni.h>
#include <android/log.h>
#include <algorithm>
#include <atomic>
#include <fstream>
#include <mutex>
#include <sched.h>
#include <string>
#include <unistd.h>
#include <vector>
#include "llama.h"

#define LOG_TAG "PithLlamaJNI"
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, LOG_TAG, __VA_ARGS__)
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, LOG_TAG, __VA_ARGS__)

namespace {
    std::mutex g_engine_mutex;
    std::mutex g_init_mutex;
    std::mutex g_err_mutex;
    std::string g_last_error;

    llama_model* g_model = nullptr;
    llama_context* g_ctx = nullptr;
    llama_sampler* g_sampler = nullptr;
    std::vector<llama_token> g_cached_tokens;
    std::atomic<bool> g_cancel_requested{false};
    bool g_backend_initialized = false;

    void set_last_error(const std::string& msg) {
        std::lock_guard<std::mutex> lock(g_err_mutex);
        g_last_error = msg;
        if (!msg.empty()) {
            LOGE("%s", msg.c_str());
        }
    }

    std::string get_last_error() {
        std::lock_guard<std::mutex> lock(g_err_mutex);
        return g_last_error;
    }

    void ensure_backend_initialized() {
        std::lock_guard<std::mutex> lock(g_init_mutex);
        if (!g_backend_initialized) {
            llama_backend_init();
            g_backend_initialized = true;
        }
    }

    long get_free_ram_mb() {
        std::ifstream f("/proc/meminfo");
        std::string key, unit;
        long value_kb = 0;
        while (f >> key >> value_kb >> unit) {
            if (key == "MemAvailable:") return value_kb / 1024L;
        }
        return -1L;
    }

    std::vector<int> get_big_core_ids() {
        long cpu_count = sysconf(_SC_NPROCESSORS_CONF);
        std::vector<int> big_ids;
        if (cpu_count <= 2) {
            for (int i = 0; i < std::max(1L, cpu_count); ++i) big_ids.push_back(i);
            return big_ids;
        }
        std::vector<long> max_freqs(cpu_count, 0L);
        long peak = 0L;
        for (long i = 0; i < cpu_count; ++i) {
            std::string p = "/sys/devices/system/cpu/cpu" + std::to_string(i) + "/cpufreq/cpuinfo_max_freq";
            std::ifstream f(p);
            if (f.is_open()) {
                long khz = 0L;
                f >> khz;
                max_freqs[i] = khz;
                if (khz > peak) peak = khz;
            }
        }
        if (peak <= 0L) {
            for (int i = 0; i < std::min(4L, cpu_count); ++i) big_ids.push_back(i);
            return big_ids;
        }
        long threshold = (peak * 80L) / 100L;
        for (long i = 0; i < cpu_count; ++i) {
            if (max_freqs[i] >= threshold) big_ids.push_back(static_cast<int>(i));
        }
        if (big_ids.size() < 2) {
            big_ids.clear();
            for (int i = 0; i < std::min(4L, cpu_count); ++i) big_ids.push_back(i);
        }
        return big_ids;
    }

    void free_resources_locked() {
        g_cached_tokens.clear();
        if (g_sampler != nullptr) { llama_sampler_free(g_sampler); g_sampler = nullptr; }
        if (g_ctx != nullptr) { llama_free(g_ctx); g_ctx = nullptr; }
        if (g_model != nullptr) { llama_model_free(g_model); g_model = nullptr; }
    }

    void rebuild_sampler_locked(float temperature, float top_p) {
        if (g_sampler != nullptr) {
            llama_sampler_free(g_sampler);
            g_sampler = nullptr;
        }
        auto sparams = llama_sampler_chain_default_params();
        g_sampler = llama_sampler_chain_init(sparams);
        if (temperature <= 0.01f) {
            llama_sampler_chain_add(g_sampler, llama_sampler_init_greedy());
        } else {
            llama_sampler_chain_add(g_sampler, llama_sampler_init_top_k(40));
            llama_sampler_chain_add(g_sampler, llama_sampler_init_top_p(std::clamp(top_p, 0.05f, 1.0f), 1));
            llama_sampler_chain_add(g_sampler, llama_sampler_init_temp(std::clamp(temperature, 0.05f, 2.0f)));
            llama_sampler_chain_add(g_sampler, llama_sampler_init_dist(LLAMA_DEFAULT_SEED));
        }
    }
}

extern "C" JNIEXPORT jstring JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeGetLastError(JNIEnv* env, jobject) {
    return env->NewStringUTF(get_last_error().c_str());
}

extern "C" JNIEXPORT jboolean JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeLoadModel(
        JNIEnv* env, jobject, jstring model_path_jstr, jint n_ctx, jint n_threads) {
    if (model_path_jstr == nullptr) return JNI_FALSE;
    const char* raw_path = env->GetStringUTFChars(model_path_jstr, nullptr);
    if (raw_path == nullptr) return JNI_FALSE;
    std::string model_path(raw_path);
    env->ReleaseStringUTFChars(model_path_jstr, raw_path);

    std::lock_guard<std::mutex> lock(g_engine_mutex);
    ensure_backend_initialized();
    free_resources_locked();
    set_last_error("");

    llama_model_params mparams = llama_model_default_params();
    mparams.n_gpu_layers = 0; // Honest CPU baseline on Android without root

    g_model = llama_model_load_from_file(model_path.c_str(), mparams);
    if (g_model == nullptr) {
        set_last_error("Failed to load GGUF model (insufficient RAM, corrupt file, or unsupported quantization).");
        return JNI_FALSE;
    }

    const auto big_cores = get_big_core_ids();
    const int big_count = static_cast<int>(big_cores.size());
    const int gen_threads = n_threads > 0 ? std::min(static_cast<int>(n_threads), std::max(1, big_count)) : std::max(1, big_count);
    long free_mb = get_free_ram_mb();
    uint32_t safe_ctx = static_cast<uint32_t>(std::max(512, static_cast<int>(n_ctx)));
    if (free_mb > 0 && free_mb < 1500L && safe_ctx > 2048U) safe_ctx = 2048U;

    llama_context_params cparams = llama_context_default_params();
    cparams.n_ctx = safe_ctx;
    cparams.n_batch = 512;
    cparams.n_ubatch = 256;
    cparams.type_k = GGML_TYPE_Q8_0;
    cparams.type_v = GGML_TYPE_Q8_0;
    cparams.n_threads = gen_threads;
    cparams.n_threads_batch = gen_threads;
    cparams.offload_kqv = false;

    g_ctx = llama_init_from_model(g_model, cparams);
    if (g_ctx == nullptr) {
        set_last_error("Failed to allocate KV context (n_ctx=" + std::to_string(safe_ctx) + "). Try lowering context size.");
        free_resources_locked();
        return JNI_FALSE;
    }

    rebuild_sampler_locked(0.6f, 0.9f);
    LOGI("Loaded model (n_ctx=%u, threads=%d, free_ram=%ldMB)", safe_ctx, gen_threads, free_mb);
    return JNI_TRUE;
}

extern "C" JNIEXPORT void JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeUnloadModel(JNIEnv*, jobject) {
    g_cancel_requested.store(true);
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    free_resources_locked();
}

extern "C" JNIEXPORT void JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeCancelGeneration(JNIEnv*, jobject) {
    g_cancel_requested.store(true);
}

extern "C" JNIEXPORT jint JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeGenerateStream(
        JNIEnv* env,
        jobject,
        jstring prompt_jstr,
        jint max_tokens,
        jfloat temperature,
        jfloat top_p,
        jobject callback_obj) {
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    if (g_model == nullptr || g_ctx == nullptr) {
        set_last_error("No model is loaded.");
        return -1;
    }
    if (prompt_jstr == nullptr || callback_obj == nullptr) return -2;

    g_cancel_requested.store(false);
    rebuild_sampler_locked(temperature, top_p);

    const char* raw_prompt = env->GetStringUTFChars(prompt_jstr, nullptr);
    if (raw_prompt == nullptr) return -2;
    std::string prompt(raw_prompt);
    env->ReleaseStringUTFChars(prompt_jstr, raw_prompt);

    const llama_vocab* vocab = llama_model_get_vocab(g_model);
    std::vector<llama_token> prompt_tokens(prompt.size() + 16);
    int n_tokens = llama_tokenize(vocab, prompt.c_str(), static_cast<int32_t>(prompt.size()),
                                  prompt_tokens.data(), static_cast<int32_t>(prompt_tokens.size()), true, true);
    if (n_tokens < 0) {
        prompt_tokens.resize(-n_tokens);
        n_tokens = llama_tokenize(vocab, prompt.c_str(), static_cast<int32_t>(prompt.size()),
                                  prompt_tokens.data(), static_cast<int32_t>(prompt_tokens.size()), true, true);
    }
    if (n_tokens <= 0) {
        set_last_error("Tokenization failed.");
        return -3;
    }
    prompt_tokens.resize(n_tokens);

    const int n_ctx = static_cast<int>(llama_n_ctx(g_ctx));
    const int reserve_gen = std::min(std::max(64, static_cast<int>(max_tokens)), n_ctx / 2);
    const int max_prompt_budget = std::max(128, n_ctx - reserve_gen - 16);
    if (static_cast<int>(prompt_tokens.size()) > max_prompt_budget) {
        prompt_tokens.erase(prompt_tokens.begin(), prompt_tokens.end() - max_prompt_budget);
    }

    // KV-cache prefix reuse
    size_t common = 0;
    const size_t max_check = std::min(g_cached_tokens.size(), prompt_tokens.size());
    while (common < max_check && g_cached_tokens[common] == prompt_tokens[common]) common++;
    if (common == prompt_tokens.size() && common > 0) common--;

    if (common == 0) {
        llama_memory_clear(llama_get_memory(g_ctx), true);
    } else if (common < g_cached_tokens.size()) {
        llama_memory_seq_rm(llama_get_memory(g_ctx), 0, static_cast<llama_pos>(common), -1);
    }

    int offset = static_cast<int>(common);
    const int total = static_cast<int>(prompt_tokens.size());
    while (offset < total) {
        if (g_cancel_requested.load()) return 0;
        const int step = std::min(256, total - offset);
        llama_batch batch = llama_batch_get_one(prompt_tokens.data() + offset, step);
        if (llama_decode(g_ctx, batch) != 0) {
            set_last_error("Prompt decode failed.");
            llama_memory_clear(llama_get_memory(g_ctx), true);
            g_cached_tokens.clear();
            return -5;
        }
        offset += step;
    }
    g_cached_tokens = prompt_tokens;

    jclass cb_class = env->GetObjectClass(callback_obj);
    jmethodID on_token_mid = env->GetMethodID(cb_class, "onToken", "(Ljava/lang/String;)Z");
    if (on_token_mid == nullptr) return -6;

    int generated = 0;
    const int limit = std::max(1, static_cast<int>(max_tokens));
    while (generated < limit) {
        if (g_cancel_requested.load()) break;
        llama_token next_tok = llama_sampler_sample(g_sampler, g_ctx, -1);
        llama_sampler_accept(g_sampler, next_tok);

        if (llama_vocab_is_eog(vocab, next_tok)) break;

        char piece[256];
        int n_chars = llama_token_to_piece(vocab, next_tok, piece, sizeof(piece) - 1, 0, true);
        if (n_chars > 0) {
            piece[n_chars] = '\0';
            jstring jpiece = env->NewStringUTF(piece);
            if (jpiece != nullptr) {
                jboolean keep = env->CallBooleanMethod(callback_obj, on_token_mid, jpiece);
                env->DeleteLocalRef(jpiece);
                if (!keep) {
                    g_cancel_requested.store(true);
                    break;
                }
            }
        }

        g_cached_tokens.push_back(next_tok);
        generated++;
        if (static_cast<int>(g_cached_tokens.size()) >= n_ctx - 4) break;

        llama_batch next_batch = llama_batch_get_one(&next_tok, 1);
        if (llama_decode(g_ctx, next_batch) != 0) {
            set_last_error("Token decode failed.");
            return -7;
        }
    }

    return generated;
}

extern "C" JNIEXPORT jstring JNICALL
Java_org_pith_android_LlamaNativeBridge_nativeGetRuntimeStats(JNIEnv* env, jobject) {
    std::lock_guard<std::mutex> lock(g_engine_mutex);
    long free_mb = get_free_ram_mb();
    bool loaded = (g_model != nullptr && g_ctx != nullptr);
    int ctx_len = loaded ? static_cast<int>(llama_n_ctx(g_ctx)) : 0;
    int cached = static_cast<int>(g_cached_tokens.size());
    std::string out = "free_ram=" + (free_mb >= 0 ? std::to_string(free_mb) + "MB" : "Unavailable") +
                      " | ctx=" + std::to_string(cached) + "/" + std::to_string(ctx_len);
    return env->NewStringUTF(out.c_str());
}
