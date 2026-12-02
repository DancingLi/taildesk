import 'platform_model.dart';
import 'tailscale_types.dart';

export 'tailscale_types.dart';

class TailscaleModel extends TailscaleStore {
  TailscaleModel({
    TailscaleStatusJsonFetcher? fetchStatusJson,
    TailscaleOnlyModeGetter? readTailscaleOnlyMode,
    TailscaleTargetValidatorFn? validateTarget,
    TailscaleOfficePresetFetcher? fetchOfficePresetJson,
  }) : super(
          fetchStatusJson:
              fetchStatusJson ?? () => bind.mainGetTailscaleStatusJson(),
          readTailscaleOnlyMode:
              readTailscaleOnlyMode ?? () => bind.mainIsTailscaleOnlyMode(),
          validateTarget: validateTarget ??
              (target) => bind.mainValidateTailscaleTarget(target: target),
          fetchOfficePresetJson: fetchOfficePresetJson ??
              (targetIp) =>
                  bind.mainGetTailscaleOfficePresetJson(targetIp: targetIp),
        );
}
