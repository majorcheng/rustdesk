#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <flutter_windows.h>

#include <type_traits>

namespace rustdesk_impeller_shim {

template <typename T, typename = void>
struct HasImpellerSwitch : std::false_type {};

template <typename T>
struct HasImpellerSwitch<
    T, std::void_t<decltype(std::declval<T&>().impeller_switch)>>
    : std::true_type {};

// Flutter 3.47+ enables Impeller (ANGLE D3D11 GLES) by default on Windows, which
// crashes across multi-window FlutterEngines and DXGI shared-handle textures.
// Forced-included into flutter_wrapper_app so both the main runner and
// desktop_multi_window sub-windows default to Skia while still compiling on
// older Flutter SDKs without FlutterDesktopEngineProperties::impeller_switch.
template <typename Props = FlutterDesktopEngineProperties>
inline FlutterDesktopEngineRef CreateEngineWithoutImpeller(
    const Props* engine_properties) {
  if constexpr (HasImpellerSwitch<Props>::value) {
    if (engine_properties != nullptr) {
      using SwitchType = decltype(engine_properties->impeller_switch);
      // FlutterDesktopImpellerSwitch: DefaultImpeller = 0, DisabledImpeller = 2.
      constexpr auto kDefaultImpeller = static_cast<SwitchType>(0);
      constexpr auto kDisabledImpeller = static_cast<SwitchType>(2);
      if (engine_properties->impeller_switch == kDefaultImpeller) {
        Props adjusted = *engine_properties;
        adjusted.impeller_switch = kDisabledImpeller;
        return ::FlutterDesktopEngineCreate(&adjusted);
      }
    }
  }
  return ::FlutterDesktopEngineCreate(engine_properties);
}

}  // namespace rustdesk_impeller_shim

#define FlutterDesktopEngineCreate \
  ::rustdesk_impeller_shim::CreateEngineWithoutImpeller
