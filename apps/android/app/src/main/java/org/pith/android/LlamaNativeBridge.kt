package org.pith.android

fun interface TokenStreamCallback {
    fun onToken(token: String): Boolean
}

/**
 * Clean JNI bridge to embedded `libpith_llama.so` (llama.cpp ARM64 CPU baseline).
 * Honestly reports `isAvailable() == false` if the native library is absent on a host/build.
 */
object LlamaNativeBridge {
    private var libraryLoaded = false

    @Volatile
    var loadedModelId: String? = null
        private set

    @Volatile
    var loadedModelName: String? = null
        private set

    init {
        libraryLoaded = try {
            System.loadLibrary("pith_llama")
            true
        } catch (_: UnsatisfiedLinkError) {
            false
        }
    }

    fun isAvailable(): Boolean = libraryLoaded

    fun loadModel(id: String, name: String, filePath: String, contextSize: Int, threads: Int): Boolean {
        if (!libraryLoaded) return false
        val ok = nativeLoadModel(filePath, contextSize, threads)
        if (ok) {
            loadedModelId = id
            loadedModelName = name
        }
        return ok
    }

    fun unloadModel() {
        if (libraryLoaded) nativeUnloadModel()
        loadedModelId = null
        loadedModelName = null
    }

    fun cancelGeneration() {
        if (libraryLoaded) nativeCancelGeneration()
    }

    fun generateStream(
        prompt: String,
        maxTokens: Int,
        temperature: Float,
        topP: Float,
        callback: TokenStreamCallback
    ): Int {
        if (!libraryLoaded) return -99
        return nativeGenerateStream(prompt, maxTokens, temperature, topP, callback)
    }

    fun getRuntimeStats(): String = if (libraryLoaded) nativeGetRuntimeStats() else "Unavailable"

    fun getLastError(): String =
        if (libraryLoaded) nativeGetLastError() else "Native llama.cpp library not bundled in this build"

    private external fun nativeGetLastError(): String
    private external fun nativeLoadModel(modelPath: String, nCtx: Int, nThreads: Int): Boolean
    private external fun nativeUnloadModel()
    private external fun nativeCancelGeneration()
    private external fun nativeGenerateStream(
        prompt: String,
        maxTokens: Int,
        temperature: Float,
        topP: Float,
        callback: TokenStreamCallback
    ): Int
    private external fun nativeGetRuntimeStats(): String
}
