// rar_cpu.cpp —— 单独一个编译单元，只为读回 __cpu_model（只在用 Zig 编时编入，见 build.rs）。
//
// clang 的 __builtin_cpu_supports() 会读全局的 __cpu_model（compiler-rt 在启动时按 cpuid 填好）。
// Zig 自带的 compiler_rt 里它只是个全零占位，所以 UnRAR（rijndael.cpp、system.cpp 等）用
// __builtin_cpu_supports 探测 AES-NI / SSE 时永远得到“不支持”，只能走纯 C 的实现。薄层按 cpuid
// 自己填 __cpu_model（见 rar.cpp 的 InitCpuModel）。这里单独放一个编译单元，是因为：
// 在定义 __cpu_model 的同一个单元里，clang 对这个内建函数采用的字段偏移与把符号当外部符号的单元
// 可能不同；而 UnRAR 的源文件都属于后者，校准与复核必须在同样的视角下做。

// 注意：C++ 里 extern "C" 后面不带 extern 的写法是定义，会与 rar.cpp 里的定义重复。
#ifdef CLAIRMAP_DEFINE_CPU_MODEL
extern "C" {
extern unsigned int __cpu_model[4];
extern unsigned int __cpu_features2[4];
}

// which 的顺序与 rar.cpp 里的特性表一致
extern "C" bool ClairmapBuiltinCpuSupport(int which)
{
  switch (which)
  {
    case 0: return __builtin_cpu_supports("sse") != 0;
    case 1: return __builtin_cpu_supports("sse2") != 0;
    case 2: return __builtin_cpu_supports("ssse3") != 0;
    case 3: return __builtin_cpu_supports("sse4.1") != 0;
    case 4: return __builtin_cpu_supports("avx") != 0;
    case 5: return __builtin_cpu_supports("avx2") != 0;
    case 6: return __builtin_cpu_supports("aes") != 0;
    case 7: return __builtin_cpu_supports("pclmul") != 0;
    default: return false;
  }
}
#endif // CLAIRMAP_DEFINE_CPU_MODEL
