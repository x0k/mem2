package dev.mem2.android.ui

import org.junit.Assert.assertFalse
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The two free functions the Settings screen uses to build a server
 * address and to decide whether plain HTTP is acceptable
 * (`SettingsScreen.kt`). Pure string work, so plain JUnit — no device.
 */
class Mem2UrlTest {

    // -- normalizeServerUrl --------------------------------------------------

    @Test
    fun normalizeServerUrl_keepsAnExplicitScheme() {
        assertEquals("https://mem2.example.org", normalizeServerUrl("https://mem2.example.org"))
        assertEquals("http://192.168.1.10:8799", normalizeServerUrl("http://192.168.1.10:8799"))
    }

    @Test
    fun normalizeServerUrl_assumesHttpsForABareHost() {
        assertEquals("https://mem2.example.org", normalizeServerUrl("mem2.example.org"))
        assertEquals("https://192.168.1.10:8799", normalizeServerUrl("192.168.1.10:8799"))
        assertEquals("https://mem2.tailnet.ts.net", normalizeServerUrl("mem2.tailnet.ts.net"))
    }

    @Test
    fun normalizeServerUrl_stripsSurroundingWhitespace() {
        assertEquals("https://mem2.example.org", normalizeServerUrl("  mem2.example.org  "))
        assertEquals(
            "http://127.0.0.1:8799",
            normalizeServerUrl("\n http://127.0.0.1:8799 \t"),
        )
    }

    @Test
    fun normalizeServerUrl_stripsTrailingSlashesOnlyAtTheEnd() {
        assertEquals("https://mem2.example.org", normalizeServerUrl("https://mem2.example.org/"))
        assertEquals("https://mem2.example.org", normalizeServerUrl("https://mem2.example.org///"))
        assertEquals("https://mem2.example.org", normalizeServerUrl("mem2.example.org/ "))
        // A path or query below the host is the server's own, and stays.
        assertEquals("https://mem2.example.org/base", normalizeServerUrl("https://mem2.example.org/base/"))
        assertEquals(
            "http://127.0.0.1:8799/health",
            normalizeServerUrl("http://127.0.0.1:8799/health"),
        )
    }

    @Test
    fun normalizeServerUrl_emptyStaysEmpty() {
        assertEquals("", normalizeServerUrl(""))
        assertEquals("", normalizeServerUrl("   "))
        assertEquals("", normalizeServerUrl("\t\n"))
        // Slashes alone are not an address.
        assertEquals("", normalizeServerUrl("///"))
    }

    @Test
    fun normalizeServerUrl_schemeTestIsLowercase() {
        // Characterises current behaviour: an uppercase scheme is not
        // recognised as a scheme, so it is treated as a (weird) host.
        assertEquals("https://HTTP://mem2.example.org", normalizeServerUrl("HTTP://mem2.example.org"))
    }

    // -- isLocalOrPrivateUrl -------------------------------------------------

    @Test
    fun isLocalOrPrivateUrl_loopbackByNameOnly() {
        assertTrue(isLocalOrPrivateUrl("http://localhost:8799"))
        assertTrue(isLocalOrPrivateUrl("http://LOCALHOST:8799")) // case-insensitive
        assertTrue(isLocalOrPrivateUrl("http://memo.local:8799"))
        // Characterises current behaviour: loopback spelled as an IPv4
        // literal, or as IPv6, is NOT recognised, so `http://127.0.0.1:8799`
        // still shows the plain-HTTP warning in Settings. The 127/8 and
        // ::1 cases are where a production fix would go.
        assertFalse(isLocalOrPrivateUrl("http://127.0.0.1:8799"))
        assertFalse(isLocalOrPrivateUrl("http://127.1.1.1"))
        assertFalse(isLocalOrPrivateUrl("http://[::1]:8799"))
    }

    @Test
    fun isLocalOrPrivateUrl_rfc1918Ranges() {
        assertTrue(isLocalOrPrivateUrl("http://10.0.0.1"))
        assertTrue(isLocalOrPrivateUrl("http://10.255.255.255"))
        assertTrue(isLocalOrPrivateUrl("http://172.16.0.1"))
        assertTrue(isLocalOrPrivateUrl("http://172.31.255.255"))
        assertTrue(isLocalOrPrivateUrl("http://192.168.1.10:8799"))
    }

    @Test
    fun isLocalOrPrivateUrl_172BoundaryIsInclusiveOf31ExclusiveOf32() {
        assertFalse(isLocalOrPrivateUrl("http://172.15.255.255")) // just below 172.16/12: public
        assertTrue(isLocalOrPrivateUrl("http://172.16.0.0"))
        assertTrue(isLocalOrPrivateUrl("http://172.31.255.255"))
        assertFalse(isLocalOrPrivateUrl("http://172.32.0.1"))
        assertFalse(isLocalOrPrivateUrl("http://172.192.0.1"))
    }

    @Test
    fun isLocalOrPrivateUrl_mdisCarrierRangeAndDiscoverySuffixes() {
        assertTrue(isLocalOrPrivateUrl("http://100.83.21.5")) // Tailscale 100.64/10
        assertTrue(isLocalOrPrivateUrl("http://memo.local:8799"))
        assertTrue(isLocalOrPrivateUrl("http://nas.lan"))
        assertTrue(isLocalOrPrivateUrl("https://memo.tailnet.ts.net"))
    }

    @Test
    fun isLocalOrPrivateUrl_publicHosts() {
        assertFalse(isLocalOrPrivateUrl("https://mem2.example.org"))
        assertFalse(isLocalOrPrivateUrl("https://sub.example.org/memo"))
        assertFalse(isLocalOrPrivateUrl("http://172.0.0.1")) // not in the 172.16/12 range
        assertFalse(isLocalOrPrivateUrl("http://192.169.1.1")) // not 192.168/16
        assertFalse(isLocalOrPrivateUrl("http://10x.example.org")) // "10." prefix is a range, not a name
        assertFalse(isLocalOrPrivateUrl("http://1.1.1.1"))
        assertFalse(isLocalOrPrivateUrl(""))
    }

    @Test
    fun isLocalOrPrivateUrl_ignoresPortAndPath() {
        assertTrue(isLocalOrPrivateUrl("http://192.168.1.10:8799/api/v1/search"))
        assertTrue(isLocalOrPrivateUrl("http://localhost/base"))
        assertTrue(isLocalOrPrivateUrl("localhost:8799/memo")) // bare host:port/path
    }
}
