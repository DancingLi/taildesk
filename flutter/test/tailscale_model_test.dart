import 'dart:convert';

import 'package:flutter_hbb/models/tailscale_types.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('OfficeStreamProfile.fromJson', () {
    test('parses direct and relayed office profiles accurately', () {
      final direct = OfficeStreamProfile.fromJson({
        'mode': 'office_direct',
        'max_bitrate_kbps': 12000,
        'target_fps': 60,
        'quality_label': 'balanced_crisp_text',
        'enable_sharp_text': true,
        'is_relayed': false,
        'relay_region': null,
      });

      expect(direct.mode, 'office_direct');
      expect(direct.maxBitrateKbps, 12000);
      expect(direct.targetFps, 60);
      expect(direct.qualityLabel, 'balanced_crisp_text');
      expect(direct.enableSharpText, isTrue);
      expect(direct.isRelayed, isFalse);
      expect(direct.relayRegion, isNull);
      expect(direct.badgeLabel, 'Office Direct · 60fps');
      expect(direct.detailSummary, '12 Mbps · Sharp Text');

      final relayed = OfficeStreamProfile.fromJson({
        'mode': 'office_derp_relay',
        'max_bitrate_kbps': 6000,
        'target_fps': 30,
        'quality_label': 'balanced_crisp_text',
        'enable_sharp_text': true,
        'is_relayed': true,
        'relay_region': 'us-vps1',
      });

      expect(relayed.isRelayed, isTrue);
      expect(relayed.relayRegion, 'us-vps1');
      expect(relayed.badgeLabel, 'DERP Crisp Text · 30fps');
      expect(relayed.detailSummary, '6 Mbps · Sharp Text · us-vps1');
    });

    test('falls back safely on null, non-map, or malformed types', () {
      final fallback = OfficeStreamProfile.fromJson('not-a-map');
      expect(fallback.mode, 'office_direct');
      expect(fallback.targetFps, 60);

      final coerced = OfficeStreamProfile.fromJson({
        'mode': 123,
        'max_bitrate_kbps': '8500',
        'target_fps': 45.0,
        'enable_sharp_text': 'false',
        'is_relayed': 'true',
        'relay_region': '  ',
      });
      expect(coerced.maxBitrateKbps, 8500);
      expect(coerced.targetFps, 45);
      expect(coerced.enableSharpText, isFalse);
      expect(coerced.isRelayed, isTrue);
      expect(coerced.relayRegion, isNull);
      expect(coerced.badgeLabel, 'DERP Crisp Text · 45fps');

      expect(OfficeStreamProfile.tryParseJsonString('{bad json'), isNull);
      expect(OfficeStreamProfile.tryParseJsonString('{}'), isNull);
    });
  });

  group('TailscalePeer', () {
    test('computes path badges, OS platform mapping, and connect targets', () {
      final directMac = TailscalePeer.fromJson({
        'id': 'n1',
        'hostname': 'my-macbook',
        'dns_name': 'my-macbook.tailnet.ts.net.',
        'ipv4': '100.64.1.5',
        'os': 'macOS',
        'online': true,
        'active': true,
        'direct_addr': '1.2.3.4:41641',
        'relay': 'us-vps1',
        'path_kind': 'direct',
        'connect_target': '100.64.1.5',
      });

      expect(directMac.resolvedPathKind, TailscalePathKind.direct);
      expect(directMac.pathBadgeLabel, 'P2P Direct');
      expect(directMac.normalizedOs, 'macos');
      expect(directMac.rustdeskPlatform, 'Mac OS');
      expect(directMac.shortDnsName, 'my-macbook');
      expect(directMac.effectiveConnectTarget, '100.64.1.5');

      final relayedWin = TailscalePeer.fromJson({
        'id': 'n2',
        'hostname': 'win-dev-box',
        'dns_name': 'win-dev-box.tailnet.ts.net',
        'ipv4': '100.64.1.9',
        'os': 'windows',
        'online': true,
        'relay': 'us-vps2',
        'path_kind': 'relay',
        'connect_target': '100.64.1.9',
      });

      expect(relayedWin.resolvedPathKind, TailscalePathKind.relay);
      expect(relayedWin.pathBadgeLabel, 'DERP Relay (us-vps2)');
      expect(relayedWin.normalizedOs, 'windows');
      expect(relayedWin.rustdeskPlatform, 'Windows');

      final offlineLinux = TailscalePeer.fromJson({
        'id': 'n3',
        'hostname': '',
        'dns_name': 'build-node.tailnet.ts.net',
        'ipv4': '100.64.1.12',
        'os': 'linux',
        'online': false,
        'path_kind': 'direct',
      });

      expect(offlineLinux.resolvedPathKind, TailscalePathKind.offline);
      expect(offlineLinux.pathBadgeLabel, 'Offline');
      expect(offlineLinux.displayName, 'build-node');
      expect(offlineLinux.effectiveConnectTarget, '100.64.1.12');
    });
  });

  group('TailscaleSnapshot', () {
    test('parses valid full status JSON and filters/sorts peers properly', () {
      final rawJson = jsonEncode({
        'available': true,
        'backend_state': 'Running',
        'tailscale_only_mode': true,
        'direct_bind_addrs': ['100.64.1.2:21118'],
        'self_node': {
          'id': 'self',
          'hostname': 'my-win-pc',
          'dns_name': 'my-win-pc.tailnet.ts.net',
          'ipv4': '100.64.1.2',
          'os': 'windows',
          'online': true,
          'path_kind': 'self',
          'connect_target': '100.64.1.2',
        },
        'peers': [
          {
            'id': 'p-offline',
            'hostname': 'alpha-offline',
            'ipv4': '100.64.1.10',
            'os': 'windows',
            'online': false,
            'path_kind': 'offline',
            'connect_target': '100.64.1.10',
          },
          {
            'id': 'p-relay',
            'hostname': 'beta-relay',
            'ipv4': '100.64.1.11',
            'os': 'linux',
            'online': true,
            'relay': 'us-vps1',
            'path_kind': 'relay',
            'connect_target': '100.64.1.11',
            'recommended_profile': {
              'mode': 'office_derp_relay',
              'max_bitrate_kbps': 6000,
              'target_fps': 30,
              'is_relayed': true,
              'relay_region': 'us-vps1',
            },
          },
          {
            'id': 'p-direct',
            'hostname': 'my-macbook',
            'dns_name': 'my-macbook.tailnet.ts.net',
            'ipv4': '100.64.1.5',
            'os': 'macos',
            'online': true,
            'active': true,
            'direct_addr': '1.2.3.4:41641',
            'path_kind': 'direct',
            'connect_target': '100.64.1.5',
            'recommended_profile': {
              'mode': 'office_direct',
              'max_bitrate_kbps': 12000,
              'target_fps': 60,
              'is_relayed': false,
            },
          },
        ],
        'error': null,
      });

      final snapshot = TailscaleSnapshot.fromJsonString(rawJson);
      expect(snapshot.available, isTrue);
      expect(snapshot.isRunning, isTrue);
      expect(snapshot.tailscaleOnlyMode, isTrue);
      expect(snapshot.directBindAddrs, ['100.64.1.2:21118']);
      expect(snapshot.selfNode?.hostname, 'my-win-pc');
      expect(snapshot.onlinePeerCount, 2);

      // Default sort: online direct -> online relay -> offline
      final sortedAll = snapshot.filterPeers();
      expect(sortedAll.map((p) => p.hostname).toList(), [
        'my-macbook',
        'beta-relay',
        'alpha-offline',
      ]);

      // Online-only filter
      final onlineOnly = snapshot.filterPeers(onlineOnly: true);
      expect(onlineOnly.map((p) => p.hostname).toList(), [
        'my-macbook',
        'beta-relay',
      ]);

      // Search by OS / IP / relay / hostname
      expect(
        snapshot.filterPeers(query: 'macos').map((p) => p.hostname),
        ['my-macbook'],
      );
      expect(
        snapshot.filterPeers(query: '100.64.1.11').map((p) => p.hostname),
        ['beta-relay'],
      );
      expect(
        snapshot.filterPeers(query: 'us-vps1').map((p) => p.hostname),
        ['beta-relay'],
      );
    });

    test('handles malformed JSON strings and unexpected shapes safely', () {
      final empty = TailscaleSnapshot.fromJsonString('');
      expect(empty.available, isFalse);
      expect(empty.isRunning, isFalse);
      expect(empty.hasError, isTrue);

      final invalidJson = TailscaleSnapshot.fromJsonString('{broken');
      expect(invalidJson.available, isFalse);
      expect(invalidJson.backendState, 'ParseError');
      expect(invalidJson.hasError, isTrue);

      final wrongRootType = TailscaleSnapshot.fromJsonString('[1, 2, 3]');
      expect(wrongRootType.available, isFalse);
      expect(wrongRootType.backendState, 'InvalidResponse');

      final partial = TailscaleSnapshot.fromJson({
        'available': 'true',
        'backend_state': 'Running',
        'peers': ['bad-entry', {'hostname': 'ok-node', 'online': 1}],
      });
      expect(partial.isRunning, isTrue);
      expect(partial.peers, hasLength(1));
      expect(partial.peers.single.hostname, 'ok-node');
      expect(partial.peers.single.online, isTrue);
    });
  });

  group('TailscaleStore lifecycle and filtering', () {
    test('refreshes, filters, validates, and disposes timer cleanly', () async {
      var calls = 0;
      final store = TailscaleStore(
        fetchStatusJson: () async {
          calls++;
          return jsonEncode({
            'available': true,
            'backend_state': 'Running',
            'tailscale_only_mode': true,
            'peers': [
              {
                'id': '1',
                'hostname': 'studio-mac',
                'ipv4': '100.64.0.8',
                'os': 'macos',
                'online': true,
                'path_kind': 'direct',
                'connect_target': '100.64.0.8',
              },
              {
                'id': '2',
                'hostname': 'win-runner',
                'ipv4': '100.64.0.9',
                'os': 'windows',
                'online': false,
                'path_kind': 'offline',
                'connect_target': '100.64.0.9',
              },
            ],
          });
        },
        readTailscaleOnlyMode: () => true,
        validateTarget: (target) => target.startsWith('100.64.'),
        fetchOfficePresetJson: (ip) async => jsonEncode({
          'mode': 'office_direct',
          'max_bitrate_kbps': 12000,
          'target_fps': 60,
          'is_relayed': false,
        }),
      );

      expect(store.isTailscaleOnlyMode, isTrue);
      await store.refresh();
      expect(calls, 1);
      expect(store.hasLoadedOnce, isTrue);
      expect(store.filteredPeers, hasLength(2));

      store.setOnlineOnly(true);
      expect(store.filteredPeers.map((p) => p.hostname), ['studio-mac']);

      store.setSearchQuery('win');
      expect(store.filteredPeers, isEmpty);

      store.setOnlineOnly(false);
      expect(store.filteredPeers.map((p) => p.hostname), ['win-runner']);

      expect(store.validateTarget('100.64.0.8'), isTrue);
      expect(store.validateTarget('8.8.8.8'), isFalse);

      final preset = await store.fetchOfficePreset('100.64.0.8');
      expect(preset, isNotNull);
      expect(preset!.targetFps, 60);

      store.startAutoRefresh(interval: const Duration(milliseconds: 50));
      store.dispose();
      // Subsequent refresh after dispose must be a safe no-op.
      await store.refresh();
    });
  });
}
