<script lang="ts">
    import { onMount, onDestroy } from "svelte"
    import { invoke } from "@tauri-apps/api/core"

    import SearchBar from "@/components/elements/SearchBar.svelte"
    import ArcReactor from "@/components/elements/ArcReactor.svelte"
    import HDivider from "@/components/elements/HDivider.svelte"
    import Stats from "@/components/elements/Stats.svelte"
    import Footer from "@/components/Footer.svelte"
    
    import {
        isJarvisRunning,
        updateJarvisStats,
        enableIpc,
        disableIpc,
        ipcConnected,
        isMuted,
        lastReloadCount,
        lastReloadError,
        toggleMuted,
        reloadCommands,
        lastError,
        translate,
        translations
    } from "@/stores"

    $: t = (key: string) => translate($translations, key)

    let processRunning = false
    let launching = false
    let wasRunning = false  // track previous state

    isJarvisRunning.subscribe((value) => {
        processRunning = value
        if (value) {
            enableIpc()
            wasRunning = true
        } else if (wasRunning) {
            // only disable if it was running before
            disableIpc()
            wasRunning = false
        }
    })

    onMount(() => {
        updateJarvisStats()
    })

    onDestroy(() => {
        disableIpc()
    })

    let reloading = false
    let reloadNotice = ""
    let reloadNoticeTimer: ReturnType<typeof setTimeout> | null = null

    // errors that come back right after a mute/unmute (e.g. the mic can't be resumed)
    let muteToggled = false
    let muteToggleTimer: ReturnType<typeof setTimeout> | null = null

    let muteError = ""

    function onToggleMuted() {
        lastError.set("")
        muteError = ""
        if (toggleMuted()) {
            muteToggled = true
            if (muteToggleTimer) clearTimeout(muteToggleTimer)
            // only errors arriving shortly after the click belong to it
            muteToggleTimer = setTimeout(() => (muteToggled = false), 3000)
        }
    }

    // keep it on screen until the next mute/unmute click
    // reload failures go to the reload notice, not here
    $: if (muteToggled && $lastError && $lastError !== $lastReloadError) {
        muteError = $lastError
        muteToggled = false
    }

    function onReloadCommands() {
        if (reloadCommands()) {
            reloading = true
            lastReloadCount.set(null)
            lastReloadError.set(null)
        }
    }

    function showReloadNotice(text: string) {
        reloadNotice = text
        if (reloadNoticeTimer) clearTimeout(reloadNoticeTimer)
        reloadNoticeTimer = setTimeout(() => (reloadNotice = ""), 6000)
    }

    // reload finished: show the new command count for a few seconds
    $: if (reloading && $lastReloadCount !== null) {
        reloading = false
        showReloadNotice(`${t('commands-reloaded')}: ${$lastReloadCount}`)
    }

    // reload failed: re-enable the button and show why (old commands stay active)
    $: if (reloading && $lastReloadError !== null) {
        reloading = false
        showReloadNotice(`${t('commands-reload-failed')}: ${$lastReloadError}`)
    }

    // don't leave the button stuck if the app went away mid-reload
    $: if (!$ipcConnected) reloading = false

    onDestroy(() => {
        if (reloadNoticeTimer) clearTimeout(reloadNoticeTimer)
        if (muteToggleTimer) clearTimeout(muteToggleTimer)
    })

    async function runAssistant() {
        launching = true
        try {
            await invoke("run_jarvis_app")
            setTimeout(async () => {
                await updateJarvisStats()
                launching = false
            }, 2500)
        } catch (err) {
            console.error("Failed to run jarvis-app:", err)
            launching = false
        }
    }
</script>

<div class="app-container assist-page">

    <div class="search search-section">
        <HDivider />
        <SearchBar />
    </div>

    <div class="reactor-section">
        <div class="reactor-wrapper" class:dimmed={!processRunning}>
            <ArcReactor />
        </div>
        
        {#if !processRunning}
            <div class="offline-badge">
                <span class="offline-icon">⚠</span>
                <span class="offline-text">{t('assistant-not-running')}</span>
                <small>{t('assistant-offline-hint')}</small>
            </div>
            <button 
                class="start-button" 
                on:click={runAssistant}
                disabled={launching}
            >
                {launching ? t('btn-starting') : t('btn-start')}
            </button>
        {/if}
    </div>

    {#if processRunning}
        <div class="assistant-controls">
            <button
                class="control-button"
                class:active={$isMuted}
                on:click={onToggleMuted}
                disabled={!$ipcConnected}
            >
                {$isMuted ? t('btn-unmute') : t('btn-mute')}
            </button>
            <button
                class="control-button"
                on:click={onReloadCommands}
                disabled={!$ipcConnected || reloading}
            >
                {t('btn-reload-commands')}
            </button>
        </div>
        <div class="assistant-controls-status">
            {#if $isMuted}
                <div class="muted-text">{t('assistant-muted')}</div>
            {/if}
            {#if muteError}
                <div class="error-text">{muteError}</div>
            {/if}
            {#if reloadNotice}
                <div class:error-text={$lastReloadError !== null}>{reloadNotice}</div>
            {/if}
        </div>
    {/if}

    <HDivider noMargin />
    <Stats />
    <Footer />
</div>