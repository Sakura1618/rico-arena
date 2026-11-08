// Write a RicoArena bot in C++, built to WebAssembly without a standard library:
//
//   clang++ --target=wasm32 -std=c++17 -O2 -nostdlib -fno-exceptions -fno-rtti \
//     -mbulk-memory -Wl,--no-entry -Wl,-z,stack-size=65536 -I sdk/cpp bot.cpp -o bot.wasm
//
// (sdk/cpp/build.sh does this.) Define a class with
//
//   void start(const rico::Start& game);
//   rico::Action decide(const rico::State& state);
//
// and write RICO_BOT(MyBot) once. The league runs the module under Wasmtime with a fuel
// budget per decision: a decision that runs out is skipped and the previous action holds
// (state.skipped says so afterwards). A trap (__builtin_trap, out-of-bounds access) loses
// the game. Floating point is deterministic: the runtime canonicalizes NaNs.
#pragma once
#include "rico_protocol.h"

namespace rico {

// ---- diagnostics ----------------------------------------------------------------------------
extern "C" __attribute__((import_module("env"), import_name("rico_log"))) void rico_log(const char* p, int n);

/// Leaves a line in the game log (256 bytes kept per call).
inline void log(const char* text) {
  int n = 0;
  while (text[n] && n < 256) n++;
  rico_log(text, n);
}

// ---- math without libm (each is one wasm instruction or a short polynomial) -----------------
inline double sqrt(double x) { return __builtin_sqrt(x); }
inline double floor(double x) { return __builtin_floor(x); }
inline double trunc(double x) { return __builtin_trunc(x); }
inline double fabs(double x) { return __builtin_fabs(x); }
inline double hypot(double x, double y) { return sqrt(x * x + y * y); }
constexpr double PI = 3.14159265358979323846;

/// atan2 with an error below 1e-6 rad: argument reduction to [0, 1] and an odd polynomial.
inline double atan2(double y, double x) {
  double ax = fabs(x), ay = fabs(y);
  if (ax == 0 && ay == 0) return 0;
  double a = ax > ay ? ay / ax : ax / ay;
  // atan(a) on [0, 1] via reduction around tan(pi/12).
  bool shifted = a > 0.2679491924311227;  // tan(pi/12)
  double t = shifted ? (a - 0.5773502691896257) / (1 + 0.5773502691896257 * a) : a;
  double t2 = t * t;
  double r = t * (1 + t2 * (-1.0 / 3 + t2 * (1.0 / 5 + t2 * (-1.0 / 7 + t2 * (1.0 / 9 + t2 * (-1.0 / 11))))));
  if (shifted) r += PI / 6;
  if (ay > ax) r = PI / 2 - r;
  if (x < 0) r = PI - r;
  return y < 0 ? -r : r;
}

template <typename T> inline T min(T a, T b) { return a < b ? a : b; }
template <typename T> inline T max(T a, T b) { return a < b ? b : a; }
template <typename T> inline T clamp(T v, T lo, T hi) { return v < lo ? lo : v > hi ? hi : v; }

/// An action from plain values: move and turn clamped to ±1024.
inline Action act(double move, double turn, bool fire = false) {
  Action a{};
  a.move = (int16_t)clamp(trunc(move), -1024.0, 1024.0);
  a.turn = (int16_t)clamp(trunc(turn), -1024.0, 1024.0);
  a.fire = fire ? 1 : 0;
  return a;
}

// ---- the module interface -------------------------------------------------------------------
struct alignas(8) Buffer {
  unsigned char bytes[sizeof(State) > sizeof(Start) ? sizeof(State) : sizeof(Start)];
};

}  // namespace rico

/// Exports rico_abi, rico_buffer, rico_start and rico_decide for the bot class `Bot`.
#define RICO_BOT(Bot)                                                                        \
  static rico::Buffer rico_buffer_;                                                         \
  static Bot rico_bot_;                                                                      \
  extern "C" __attribute__((export_name("rico_abi"))) int rico_abi() {                       \
    return (int)rico::API_VERSION;                                                           \
  }                                                                                          \
  extern "C" __attribute__((export_name("rico_buffer"))) int rico_buffer() {                 \
    return (int)(unsigned long)&rico_buffer_;                                                \
  }                                                                                          \
  extern "C" __attribute__((export_name("rico_start"))) int rico_start() {                   \
    rico_bot_ = Bot();                                                                       \
    rico_bot_.start(*reinterpret_cast<const rico::Start*>(rico_buffer_.bytes));              \
    return 0;                                                                                \
  }                                                                                          \
  extern "C" __attribute__((export_name("rico_decide"))) int rico_decide() {                 \
    rico::Action a = rico_bot_.decide(*reinterpret_cast<const rico::State*>(rico_buffer_.bytes)); \
    *reinterpret_cast<rico::Action*>(rico_buffer_.bytes) = a;                                \
    return 0;                                                                                \
  }
