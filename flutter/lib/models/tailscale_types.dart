import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

String _asString(dynamic value, [String fallback = '']) {
  if (value is String) return value;
  if (value == null) return fallback;
  return value.toString();
}

String? _asNullableString(dynamic value) {
  if (value == null) return null;
  final s = value.toString().trim();
  return s.isEmpty ? null : s;
}

bool _asBool(dynamic value, [bool fallback = false]) {
  if (value is bool) return value;
  if (value is num) return value != 0;
  if (value is String) {
    final lower = value.trim().toLowerCase();
    if (lower == 'true' || lower == '1' || lower == 'yes' || lower == 'y') {
      return true;
    }
    if (lower == 'false' || lower == '0' || lower == 'no' || lower == 'n') {
      return false;
    }
  }
  return fallback;
}

int _asInt(dynamic value, [int fallback = 0]) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  if (value is String) return int.tryParse(value.trim()) ?? fallback;
  return fallback;
}

List<String> _asStringList(dynamic value) {
  if (value is! List) return const [];
  return value
      .map((item) => _asString(item).trim())
      .where((item) => item.isNotEmpty)
      .toList(growable: false);
}

enum TailscalePathKind {
  direct,
  relay,
  offline,
  self,
  unknown,
}

class OfficeStreamProfile {
  final String mode;
  final int maxBitrateKbps;
  final int targetFps;
  final String qualityLabel;
  final bool enableSharpText;
  final bool isRelayed;
  final String? relayRegion;

  const OfficeStreamProfile({
    this.mode = 'office_direct',
    this.maxBitrateKbps = 12000,
    this.targetFps = 60,
    this.qualityLabel = 'balanced_crisp_text',
    this.enableSharpText = true,
    this.isRelayed = false,
    this.relayRegion,
  });

  factory OfficeStreamProfile.fromJson(dynamic json) {
    if (json is! Map) {
      return const OfficeStreamProfile();
    }
    final isRelayed = _asBool(json['is_relayed'], false);
    final defaultMode = isRelayed ? 'office_derp_relay' : 'office_direct';
    final defaultFps = isRelayed ? 30 : 60;
    final defaultBitrate = isRelayed ? 6000 : 12000;
    final mode = _asString(json['mode'], defaultMode).trim();
    return OfficeStreamProfile(
      mode: mode.isEmpty ? defaultMode : mode,
      maxBitrateKbps: _asInt(json['max_bitrate_kbps'], defaultBitrate),
      targetFps: _asInt(json['target_fps'], defaultFps),
      qualityLabel:
          _asString(json['quality_label'], 'balanced_crisp_text').trim(),
      enableSharpText: _asBool(json['enable_sharp_text'], true),
      isRelayed: isRelayed,
      relayRegion: _asNullableString(json['relay_region']),
    );
  }

  static OfficeStreamProfile? tryParseJsonString(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return null;
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is Map && decoded.isNotEmpty) {
        return OfficeStreamProfile.fromJson(decoded);
      }
    } catch (_) {}
    return null;
  }

  String get badgeLabel {
    final lowerMode = mode.toLowerCase();
    final fpsSuffix = targetFps > 0 ? ' · ${targetFps}fps' : '';
    if (isRelayed || lowerMode.contains('relay') || lowerMode.contains('derp')) {
      return 'DERP Crisp Text$fpsSuffix';
    }
    if (lowerMode == 'office_direct' || lowerMode.contains('direct')) {
      return 'Office Direct$fpsSuffix';
    }
    final prettyMode = mode
        .split('_')
        .where((part) => part.isNotEmpty)
        .map((part) => part[0].toUpperCase() + part.substring(1))
        .join(' ');
    return '${prettyMode.isEmpty ? 'Office' : prettyMode}$fpsSuffix';
  }

  String get detailSummary {
    final parts = <String>[];
    if (maxBitrateKbps > 0) {
      if (maxBitrateKbps >= 1000 && maxBitrateKbps % 1000 == 0) {
        parts.add('${maxBitrateKbps ~/ 1000} Mbps');
      } else {
        parts.add('$maxBitrateKbps kbps');
      }
    }
    if (enableSharpText) {
      parts.add('Sharp Text');
    }
    if (relayRegion != null && relayRegion!.isNotEmpty && isRelayed) {
      parts.add(relayRegion!);
    }
    return parts.join(' · ');
  }
}

class TailscalePeer {
  final String id;
  final String hostname;
  final String dnsName;
  final String ipv4;
  final String ipv6;
  final String os;
  final bool online;
  final bool active;
  final String? directAddr;
  final String? relay;
  final String pathKind;
  final String connectTarget;
  final OfficeStreamProfile? recommendedProfile;

  const TailscalePeer({
    this.id = '',
    this.hostname = '',
    this.dnsName = '',
    this.ipv4 = '',
    this.ipv6 = '',
    this.os = '',
    this.online = false,
    this.active = false,
    this.directAddr,
    this.relay,
    this.pathKind = 'unknown',
    this.connectTarget = '',
    this.recommendedProfile,
  });

  factory TailscalePeer.fromJson(dynamic json) {
    if (json is! Map) {
      return const TailscalePeer();
    }
    final rawProfile = json['recommended_profile'];
    return TailscalePeer(
      id: _asString(json['id']).trim(),
      hostname: _asString(json['hostname']).trim(),
      dnsName: _asString(json['dns_name']).trim(),
      ipv4: _asString(json['ipv4']).trim(),
      ipv6: _asString(json['ipv6']).trim(),
      os: _asString(json['os']).trim(),
      online: _asBool(json['online'], false),
      active: _asBool(json['active'], false),
      directAddr: _asNullableString(json['direct_addr']),
      relay: _asNullableString(json['relay']),
      pathKind: _asString(json['path_kind'], 'unknown').trim().toLowerCase(),
      connectTarget: _asString(json['connect_target']).trim(),
      recommendedProfile: rawProfile is Map
          ? OfficeStreamProfile.fromJson(rawProfile)
          : null,
    );
  }

  TailscalePathKind get resolvedPathKind {
    if (pathKind == 'self') return TailscalePathKind.self;
    if (!online || pathKind == 'offline') return TailscalePathKind.offline;
    if (pathKind == 'direct') return TailscalePathKind.direct;
    if (pathKind == 'relay' ||
        pathKind == 'derp' ||
        recommendedProfile?.isRelayed == true) {
      return TailscalePathKind.relay;
    }
    if (directAddr != null && directAddr!.isNotEmpty) {
      return TailscalePathKind.direct;
    }
    if (relay != null && relay!.isNotEmpty) {
      return TailscalePathKind.relay;
    }
    return TailscalePathKind.unknown;
  }

  String get pathBadgeLabel {
    switch (resolvedPathKind) {
      case TailscalePathKind.direct:
        return 'P2P Direct';
      case TailscalePathKind.relay:
        final region = recommendedProfile?.relayRegion ?? relay ?? '';
        return region.isNotEmpty ? 'DERP Relay ($region)' : 'DERP Relay';
      case TailscalePathKind.offline:
        return 'Offline';
      case TailscalePathKind.self:
        return 'This Device';
      case TailscalePathKind.unknown:
        return 'Standby';
    }
  }

  String get normalizedOs {
    final lower = os.trim().toLowerCase();
    if (lower.contains('win')) return 'windows';
    if (lower.contains('mac') || lower.contains('darwin')) return 'macos';
    if (lower.contains('linux') ||
        lower.contains('ubuntu') ||
        lower.contains('debian') ||
        lower.contains('fedora')) {
      return 'linux';
    }
    if (lower.contains('android')) return 'android';
    if (lower.contains('ios') || lower.contains('iphone') || lower.contains('ipad')) {
      return 'ios';
    }
    return 'unknown';
  }

  String get rustdeskPlatform {
    switch (normalizedOs) {
      case 'windows':
        return 'Windows';
      case 'macos':
        return 'Mac OS';
      case 'linux':
        return 'Linux';
      case 'android':
        return 'Android';
      default:
        return '';
    }
  }

  String get osDisplayLabel {
    switch (normalizedOs) {
      case 'windows':
        return 'Windows';
      case 'macos':
        return 'macOS';
      case 'linux':
        return 'Linux';
      case 'android':
        return 'Android';
      case 'ios':
        return 'iOS';
      default:
        return os.isEmpty ? 'Unknown' : os;
    }
  }

  String get shortDnsName {
    final trimmed = dnsName.endsWith('.')
        ? dnsName.substring(0, dnsName.length - 1)
        : dnsName;
    if (trimmed.isEmpty) return '';
    return trimmed.split('.').first;
  }

  String get primaryIp => ipv4.isNotEmpty ? ipv4 : ipv6;

  String get effectiveConnectTarget {
    if (connectTarget.isNotEmpty) return connectTarget;
    if (ipv4.isNotEmpty) return ipv4;
    if (dnsName.isNotEmpty) return dnsName;
    return ipv6;
  }

  String get displayName {
    if (hostname.isNotEmpty) return hostname;
    if (shortDnsName.isNotEmpty) return shortDnsName;
    if (effectiveConnectTarget.isNotEmpty) return effectiveConnectTarget;
    return id.isNotEmpty ? id : 'Unknown Device';
  }

  bool matchesQuery(String query) {
    final q = query.trim().toLowerCase();
    if (q.isEmpty) return true;
    return hostname.toLowerCase().contains(q) ||
        dnsName.toLowerCase().contains(q) ||
        ipv4.toLowerCase().contains(q) ||
        ipv6.toLowerCase().contains(q) ||
        os.toLowerCase().contains(q) ||
        osDisplayLabel.toLowerCase().contains(q) ||
        connectTarget.toLowerCase().contains(q) ||
        (relay?.toLowerCase().contains(q) ?? false) ||
        id.toLowerCase().contains(q);
  }
}

class TailscaleSnapshot {
  final bool available;
  final String backendState;
  final bool tailscaleOnlyMode;
  final List<String> directBindAddrs;
  final TailscalePeer? selfNode;
  final List<TailscalePeer> peers;
  final String? error;

  const TailscaleSnapshot({
    this.available = false,
    this.backendState = 'Stopped',
    this.tailscaleOnlyMode = false,
    this.directBindAddrs = const [],
    this.selfNode,
    this.peers = const [],
    this.error,
  });

  const TailscaleSnapshot.empty({
    this.available = false,
    this.backendState = 'Unknown',
    this.tailscaleOnlyMode = false,
    this.directBindAddrs = const [],
    this.selfNode,
    this.peers = const [],
    this.error,
  });

  factory TailscaleSnapshot.fromJson(dynamic json) {
    if (json is! Map) {
      return const TailscaleSnapshot(
        available: false,
        backendState: 'InvalidResponse',
        error: 'Malformed Tailscale status payload',
      );
    }

    final rawSelf = json['self_node'];
    final rawPeers = json['peers'];
    final parsedPeers = <TailscalePeer>[];
    if (rawPeers is List) {
      for (final entry in rawPeers) {
        if (entry is Map) {
          parsedPeers.add(TailscalePeer.fromJson(entry));
        }
      }
    }

    return TailscaleSnapshot(
      available: _asBool(json['available'], false),
      backendState: _asString(json['backend_state'], 'Unknown').trim(),
      tailscaleOnlyMode: _asBool(json['tailscale_only_mode'], false),
      directBindAddrs: _asStringList(json['direct_bind_addrs']),
      selfNode: rawSelf is Map ? TailscalePeer.fromJson(rawSelf) : null,
      peers: List<TailscalePeer>.unmodifiable(parsedPeers),
      error: _asNullableString(json['error']),
    );
  }

  factory TailscaleSnapshot.fromJsonString(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      return const TailscaleSnapshot(
        available: false,
        backendState: 'Unavailable',
        error: 'Empty Tailscale status response',
      );
    }
    try {
      final decoded = jsonDecode(trimmed);
      return TailscaleSnapshot.fromJson(decoded);
    } catch (e) {
      return TailscaleSnapshot(
        available: false,
        backendState: 'ParseError',
        error: 'Failed to parse Tailscale status: $e',
      );
    }
  }

  bool get isRunning => available && backendState.toLowerCase() == 'running';

  bool get hasError => error != null && error!.trim().isNotEmpty;

  int get onlinePeerCount => peers.where((p) => p.online).length;

  List<TailscalePeer> filterPeers({
    String query = '',
    bool onlineOnly = false,
    bool sort = true,
  }) {
    final filtered = peers.where((peer) {
      if (onlineOnly && !peer.online) return false;
      return peer.matchesQuery(query);
    }).toList();

    if (sort) {
      filtered.sort(comparePeers);
    }
    return filtered;
  }

  static int _pathPriority(TailscalePeer peer) {
    switch (peer.resolvedPathKind) {
      case TailscalePathKind.direct:
        return 0;
      case TailscalePathKind.relay:
        return 1;
      case TailscalePathKind.unknown:
        return 2;
      case TailscalePathKind.self:
        return 3;
      case TailscalePathKind.offline:
        return 4;
    }
  }

  static int comparePeers(TailscalePeer a, TailscalePeer b) {
    if (a.online != b.online) {
      return a.online ? -1 : 1;
    }
    final pathCmp = _pathPriority(a).compareTo(_pathPriority(b));
    if (pathCmp != 0) return pathCmp;
    if (a.active != b.active) {
      return a.active ? -1 : 1;
    }
    final nameCmp =
        a.displayName.toLowerCase().compareTo(b.displayName.toLowerCase());
    if (nameCmp != 0) return nameCmp;
    return a.primaryIp.compareTo(b.primaryIp);
  }
}

typedef TailscaleStatusJsonFetcher = Future<String> Function();
typedef TailscaleOnlyModeGetter = bool Function();
typedef TailscaleTargetValidatorFn = bool Function(String target);
typedef TailscaleOfficePresetFetcher = Future<String> Function(String targetIp);

class TailscaleStore extends ChangeNotifier {
  final TailscaleStatusJsonFetcher _fetchStatusJson;
  final TailscaleOnlyModeGetter _readTailscaleOnlyMode;
  final TailscaleTargetValidatorFn _validateTargetFn;
  final TailscaleOfficePresetFetcher _fetchOfficePresetJson;

  TailscaleSnapshot _snapshot = const TailscaleSnapshot.empty();
  bool _isLoading = false;
  bool _hasLoadedOnce = false;
  bool _isTailscaleOnlyMode = false;
  String _searchQuery = '';
  bool _onlineOnly = false;
  DateTime? _lastUpdatedAt;
  Timer? _refreshTimer;
  bool _disposed = false;

  TailscaleStore({
    required TailscaleStatusJsonFetcher fetchStatusJson,
    required TailscaleOnlyModeGetter readTailscaleOnlyMode,
    required TailscaleTargetValidatorFn validateTarget,
    required TailscaleOfficePresetFetcher fetchOfficePresetJson,
  })  : _fetchStatusJson = fetchStatusJson,
        _readTailscaleOnlyMode = readTailscaleOnlyMode,
        _validateTargetFn = validateTarget,
        _fetchOfficePresetJson = fetchOfficePresetJson {
    _isTailscaleOnlyMode = _safeReadTailscaleOnlyMode();
  }

  TailscaleSnapshot get snapshot => _snapshot;
  bool get isLoading => _isLoading;
  bool get hasLoadedOnce => _hasLoadedOnce;
  String get searchQuery => _searchQuery;
  bool get onlineOnly => _onlineOnly;
  DateTime? get lastUpdatedAt => _lastUpdatedAt;

  bool get isTailscaleOnlyMode {
    final current = _safeReadTailscaleOnlyMode();
    if (current != _isTailscaleOnlyMode) {
      _isTailscaleOnlyMode = current;
    }
    return _isTailscaleOnlyMode || _snapshot.tailscaleOnlyMode;
  }

  List<TailscalePeer> get filteredPeers => _snapshot.filterPeers(
        query: _searchQuery,
        onlineOnly: _onlineOnly,
        sort: true,
      );

  bool _safeReadTailscaleOnlyMode() {
    try {
      return _readTailscaleOnlyMode();
    } catch (_) {
      return _snapshot.tailscaleOnlyMode;
    }
  }

  Future<void> refresh() async {
    if (_disposed || _isLoading) return;
    _isLoading = true;
    _notifySafe();

    try {
      final raw = await _fetchStatusJson();
      if (_disposed) return;
      _snapshot = TailscaleSnapshot.fromJsonString(raw);
      _isTailscaleOnlyMode = _safeReadTailscaleOnlyMode();
      _lastUpdatedAt = DateTime.now();
    } catch (e) {
      if (_disposed) return;
      _snapshot = TailscaleSnapshot(
        available: false,
        backendState: 'Error',
        tailscaleOnlyMode: _safeReadTailscaleOnlyMode(),
        error: e.toString(),
      );
    } finally {
      _hasLoadedOnce = true;
      _isLoading = false;
      _notifySafe();
    }
  }

  void startAutoRefresh({Duration interval = const Duration(seconds: 5)}) {
    _refreshTimer?.cancel();
    _refreshTimer = Timer.periodic(interval, (_) {
      if (!_disposed) {
        refresh();
      }
    });
  }

  void stopAutoRefresh() {
    _refreshTimer?.cancel();
    _refreshTimer = null;
  }

  void setSearchQuery(String query) {
    if (_searchQuery != query) {
      _searchQuery = query;
      _notifySafe();
    }
  }

  void setOnlineOnly(bool value) {
    if (_onlineOnly != value) {
      _onlineOnly = value;
      _notifySafe();
    }
  }

  bool validateTarget(String target) {
    try {
      return _validateTargetFn(target.trim());
    } catch (_) {
      return false;
    }
  }

  Future<OfficeStreamProfile?> fetchOfficePreset(String targetIp) async {
    final trimmed = targetIp.trim();
    if (trimmed.isEmpty) return null;
    try {
      final raw = await _fetchOfficePresetJson(trimmed);
      return OfficeStreamProfile.tryParseJsonString(raw);
    } catch (_) {
      return null;
    }
  }

  void _notifySafe() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    stopAutoRefresh();
    super.dispose();
  }
}
