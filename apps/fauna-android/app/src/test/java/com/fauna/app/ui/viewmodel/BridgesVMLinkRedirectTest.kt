package com.fauna.app.ui.viewmodel

import androidx.test.core.app.ApplicationProvider
import com.fauna.app.core.ApiClient
import com.fauna.app.core.WardAsks
import com.fauna.app.testing.FaunaRobolectricTestRunner
import com.fauna.ffi.FfiLinkReply
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.mockito.Mockito.mock
import org.mockito.Mockito.`when` as whenever
import org.robolectric.annotation.Config

/**
 * [BridgesVM.linkBridge] opens a link reply's OAuth page only when it is
 * `https://` (`LinkReply::safe_redirect_url`, the shared check): the URL comes
 * from the nest and is untrusted.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class BridgesVMLinkRedirectTest {

    @Before
    fun installMainDispatcher() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun removeMainDispatcher() = Dispatchers.resetMain()

    private val context = ApplicationProvider.getApplicationContext<android.app.Application>()

    private fun link(url: String?): Pair<BridgesVM, List<String>> = runBlocking {
        val api = mock(ApiClient::class.java)
        whenever(api.wardAsks).thenReturn(WardAsks())
        whenever(api.listBridges()).thenReturn(emptyList())
        whenever(api.linkBridge("bluesky", "oauth", emptyMap()))
            .thenReturn(FfiLinkReply(linked = false, identity = null, redirectUrl = url))
        val vm = BridgesVM(api, context)
        val opened = mutableListOf<String>()
        vm.linkBridge("bluesky", "oauth", emptyMap()) { opened += it }
        vm to opened
    }

    @Test
    fun anHttpsPageIsOpened() {
        val (vm, opened) = link("https://bsky.social/oauth")
        assertEquals(listOf("https://bsky.social/oauth"), opened)
        assertNull(vm.error.value)
    }

    @Test
    fun aNonHttpsPageIsRefusedAndNeverOpened() {
        for (bad in listOf("http://evil.example/", "javascript:alert(1)", "intent://x#Intent;end")) {
            val (vm, opened) = link(bad)
            assertEquals(bad, emptyList<String>(), opened)
            assertNotNull(bad, vm.error.value)
        }
    }
}
