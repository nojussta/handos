package com.handos.bmw

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext

enum class AdapterKind {
    ENET_ETH,
    MHD_WIFI,
    KDCAN_USB,
}

data class DetectedAdapter(
    val id: String,
    val kind: AdapterKind,
    val name: String,
    val detail: String,
    val endpoint: String,
    val isReady: Boolean,
    val needsPermission: Boolean = false,
)

/**
 * Automatically probes for reachable MHD Universal WiFi adapters and attached FTDI K+DCAN USB cables.
 */
object AdapterDiscovery {
    private val DEFAULT_MHD_ENDPOINTS = listOf(
        HandosBridge.DEFAULT_MHD_HOST,
        "192.168.1.1:6801",
    )

    suspend fun detectAll(
        context: Context,
        extraMhdCandidates: List<String> = emptyList(),
    ): List<DetectedAdapter> = withContext(Dispatchers.IO) {
        val wifiNetwork = MhdWifiBinder.findWifiNetwork(context)
        val gatewayHost = MhdWifiBinder.getWifiGatewayHost(context)

        val candidates = buildList {
            if (!gatewayHost.isNullOrBlank()) {
                add("$gatewayHost:6801")
            }
            addAll(DEFAULT_MHD_ENDPOINTS)
            for (extra in extraMhdCandidates) {
                val trimmed = extra.trim()
                if (trimmed.isNotEmpty()) add(trimmed)
            }
        }.distinct()

        val mhdAdapters = coroutineScope {
            candidates.map { candidate ->
                async {
                    val reachable = MhdWifiBinder.probeTcpEndpoint(wifiNetwork, candidate, timeoutMs = 2000)
                    if (reachable) {
                        DetectedAdapter(
                            id = "mhd:$candidate",
                            kind = AdapterKind.MHD_WIFI,
                            name = "MHD Universal WiFi",
                            detail = "$candidate (WiFi reachable)",
                            endpoint = candidate,
                            isReady = true,
                            needsPermission = false,
                        )
                    } else {
                        null
                    }
                }
            }.awaitAll().filterNotNull()
        }

        val kdcanAdapters = KdcanUsbManager.detectDevices(context).map { dev ->
            DetectedAdapter(
                id = "kdcan:${dev.deviceName}",
                kind = AdapterKind.KDCAN_USB,
                name = "K+DCAN USB (FTDI)",
                detail = if (dev.hasPermission) {
                    "${dev.label} (Ready)"
                } else {
                    "${dev.label} (Tap to grant USB permission)"
                },
                endpoint = dev.deviceName,
                isReady = dev.hasPermission,
                needsPermission = !dev.hasPermission,
            )
        }

        val ethNetwork = MhdWifiBinder.findEthernetNetwork(context)
        val ethIface = MhdWifiBinder.findEthernetInterface()
        val enetDiscovered: Pair<String, String?>? = if (ethNetwork != null || ethIface != null) {
            MhdWifiBinder.discoverEnetZgw(ethNetwork)
                ?: ethIface?.second?.let { localIp ->
                    MhdWifiBinder.probeEnetSubnet(localIp)?.let { it to null }
                }
        } else {
            null
        }
        val enetAdapters = if (enetDiscovered != null) {
            val (hostPort, vin) = enetDiscovered
            listOf(
                DetectedAdapter(
                    id = "enet:$hostPort",
                    kind = AdapterKind.ENET_ETH,
                    name = "ENET (RJ45 Ethernet)",
                    detail = if (vin != null) "$hostPort (VIN $vin)" else "$hostPort (ZGW reachable)",
                    endpoint = hostPort,
                    isReady = true,
                    needsPermission = false,
                )
            )
        } else if (ethNetwork != null || ethIface != null) {
            val ifaceLabel = ethIface?.let { "${it.first} (${it.second.hostAddress})" } ?: "eth"
            listOf(
                DetectedAdapter(
                    id = "enet:eth",
                    kind = AdapterKind.ENET_ETH,
                    name = "ENET (RJ45 Ethernet)",
                    detail = "$ifaceLabel connected (no ZGW reply — check ignition)",
                    endpoint = "169.254.28.38:6801",
                    isReady = false,
                    needsPermission = false,
                )
            )
        } else {
            emptyList()
        }

        enetAdapters + mhdAdapters + kdcanAdapters
    }
}
