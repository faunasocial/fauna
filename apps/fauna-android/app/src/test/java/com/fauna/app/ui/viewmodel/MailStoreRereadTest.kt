package com.fauna.app.ui.viewmodel

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The account-store edge's mail re-read ([rereadAtStoreReady];
 * `mail-settings.md` § Errors & edge cases, *Controls wait for their reads*):
 * a first read refused before the store came up is read again at the edge, and
 * a read that resolved before it is never made twice; a read still refused
 * after the edge reads again at each store change notice
 * ([rereadAtStoreChange]). FFI-free: the machine
 * and the edge are fakes.
 */
@ExperimentalCoroutinesApi
class MailStoreRereadTest {

    /** A machine whose reads are refused until [storeUp]. */
    private class FakeMachine {
        var storeUp = false
        var read = false
        var hydrates = 0
        suspend fun hydrate() {
            hydrates += 1
            if (!storeUp) throw IllegalStateException("common.needs_nest")
            read = true
        }
    }

    @Test
    fun a_first_read_refused_before_the_store_came_up_is_read_again_at_the_edge() = runTest {
        val m = FakeMachine()
        runCatching { m.hydrate() }
        assertFalse("the mount's read was refused: still loading", m.read)

        val edge = CompletableDeferred<Unit>()
        val reread = async {
            rereadAtStoreReady(read = { m.read }, storeReady = { edge.await() }, hydrate = { m.hydrate() })
        }
        runCurrent()
        assertEquals("nothing reads before the store is up", 1, m.hydrates)

        m.storeUp = true
        edge.complete(Unit)
        assertTrue(reread.await())
        assertEquals(2, m.hydrates)
        assertTrue("waiting alone made the read resolve", m.read)
    }

    @Test
    fun a_read_that_resolved_before_the_edge_is_not_made_twice() = runTest {
        val m = FakeMachine().apply { storeUp = true }
        m.hydrate()
        assertFalse(rereadAtStoreReady(read = { m.read }, storeReady = {}, hydrate = { m.hydrate() }))
        assertEquals(1, m.hydrates)

        val late = FakeMachine()
        val edge = CompletableDeferred<Unit>()
        val reread = async {
            rereadAtStoreReady(read = { late.read }, storeReady = { edge.await() }, hydrate = { late.hydrate() })
        }
        runCurrent()
        late.storeUp = true
        late.hydrate() // the page's own read landed first
        edge.complete(Unit)
        assertFalse("the live snapshot decides at the edge", reread.await())
        assertEquals(1, late.hydrates)
    }

    /**
     * A plain reader/writer of a store the sync agent hosts: its reads are
     * refused until the agent's first listing lands, a sibling's commit that
     * can come after the store-ready edge — the store's change notice. Each
     * notice re-reads while unread; a resolved read is never read again
     * ([rereadAtStoreChange]; met on tui on the 0.1.7 candidate reading).
     */
    @Test
    fun a_read_still_refused_after_the_edge_is_read_again_at_each_store_change() = runTest {
        val m = FakeMachine()
        val changes = MutableSharedFlow<Unit>()
        var published = 0
        val watch = async {
            rereadAtStoreChange(
                read = { m.read },
                changes = changes,
                hydrate = { m.hydrate() },
                reread = { published += 1 },
            )
        }
        runCurrent()
        runCatching { m.hydrate() } // the visit's own read, refused
        assertEquals(1, m.hydrates)

        changes.emit(Unit) // a commit that is not yet the agent's listing
        runCurrent()
        assertEquals("a notice while unread reads again", 2, m.hydrates)
        assertFalse(m.read)

        m.storeUp = true
        changes.emit(Unit) // the agent's first listing lands
        runCurrent()
        assertEquals(3, m.hydrates)
        assertTrue("waiting alone made the read resolve", m.read)
        assertEquals("each re-read is published", 2, published)
        watch.await()

        changes.tryEmit(Unit)
        runCurrent()
        assertEquals("a resolved read is never read again", 3, m.hydrates)
    }

    @Test
    fun a_store_change_finds_a_resolved_read_and_reads_nothing() = runTest {
        val m = FakeMachine().apply { storeUp = true }
        m.hydrate()
        rereadAtStoreChange(read = { m.read }, changes = MutableSharedFlow(), hydrate = { m.hydrate() })
        assertEquals("already resolved: no watch, no read", 1, m.hydrates)

        val late = FakeMachine()
        val changes = MutableSharedFlow<Unit>()
        val watch = async {
            rereadAtStoreChange(read = { late.read }, changes = changes, hydrate = { late.hydrate() })
        }
        runCurrent()
        late.storeUp = true
        late.hydrate() // the page's own read resolved first
        changes.emit(Unit)
        watch.await()
        assertEquals("the live snapshot decides at the notice", 1, late.hydrates)
    }
}
