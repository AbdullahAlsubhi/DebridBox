import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  AccountView,
  AccountWithInfo,
  AddTorrentResult,
  AppSettings,
  BrowserBridgeStatus,
  BrowserCapturedEvent,
  BrowserPairRequestEvent,
  ChecksumResult,
  CloudItem,
  CloudItemKind,
  CustomIndexer,
  DebridProviderKind,
  DiskSpaceInfo,
  DownloadCompletedEvent,
  DownloadEvent,
  DownloadPriority,
  DownloadTask,
  DownloadsSnapshot,
  ExistingSubtitleInfo,
  ExternalIntake,
  HatchZipStatus,
  IndexerHealthStatus,
  LocalTorznabCandidate,
  PlatformInfo,
  PluginUpdateReport,
  ProtocolAssociationStatus,
  PythonRuntimeStatus,
  QbitImportCandidate,
  QuickActionOutcome,
  RemoteZipEntry,
  RemoteZipListing,
  RemoteZipProgressEvent,
  SearchCategory,
  SearchEngineDescriptor,
  SearchPluginInfo,
  SearchResponse,
  SettingsImportSummary,
  SubtitleFetchReport,
  TorrentAction,
  UpdateCheckResult,
  UpdateProgressEvent,
  UserAccountInfo,
  WatchCheckSummary,
  WatchItem,
} from "../types";

export const api = {
  // Settings
  getSettings: () => invoke<AppSettings>("get_settings"),
  updateSettings: (settings: AppSettings) =>
    invoke<AppSettings>("update_settings", { settings }),
  rememberSaveDir: (dir: string) =>
    invoke<AppSettings>("remember_save_dir", { dir }),
  removeRecentSaveDir: (dir: string) =>
    invoke<AppSettings>("remove_recent_save_dir", { dir }),
  rememberSearchQuery: (query: string) =>
    invoke<AppSettings>("remember_search_query", { query }),
  removeRecentSearch: (query: string) =>
    invoke<AppSettings>("remove_recent_search", { query }),
  clearRecentSearches: () => invoke<AppSettings>("clear_recent_searches"),
  checkForUpdates: (feedUrl?: string | null) =>
    invoke<UpdateCheckResult>("check_for_updates", { feedUrl: feedUrl ?? null }),
  downloadAndInstallUpdate: (downloadUrl: string, version: string) =>
    invoke<string>("download_and_install_update", { downloadUrl, version }),
  onUpdateProgress: (
    handler: (evt: UpdateProgressEvent) => void
  ): Promise<UnlistenFn> =>
    listen<UpdateProgressEvent>("update:progress", (e) => handler(e.payload)),

  // Accounts
  listAccounts: () => invoke<AccountView[]>("list_accounts"),
  addAccount: (
    provider: DebridProviderKind,
    label: string,
    apiKey: string,
    setActive = true
  ) =>
    invoke<AccountWithInfo>("add_account", {
      provider,
      label,
      apiKey,
      setActive,
    }),
  testApiKey: (provider: DebridProviderKind, apiKey: string) =>
    invoke<UserAccountInfo>("test_api_key", { provider, apiKey }),
  setActiveAccount: (accountId: string) =>
    invoke<AccountView[]>("set_active_account", { accountId }),
  deleteAccount: (accountId: string) =>
    invoke<AccountView[]>("delete_account", { accountId }),
  getActiveUserInfo: () => invoke<AccountWithInfo | null>("get_active_user_info"),

  // Search
  listSearchEngines: () =>
    invoke<SearchEngineDescriptor[]>("list_search_engines"),
  listCustomIndexers: () => invoke<CustomIndexer[]>("list_custom_indexers"),
  saveCustomIndexer: (params: {
    id?: string | null;
    name: string;
    url: string;
    apiKey: string;
    enabled: boolean;
  }) => invoke<CustomIndexer>("save_custom_indexer", params),
  deleteCustomIndexer: (id: string) =>
    invoke<void>("delete_custom_indexer", { id }),
  getPythonRuntimeStatus: () =>
    invoke<PythonRuntimeStatus>("get_python_runtime_status"),
  listSearchPlugins: () => invoke<SearchPluginInfo[]>("list_search_plugins"),
  installSearchPluginFromUrl: (url: string) =>
    invoke<SearchPluginInfo>("install_search_plugin_from_url", { url }),
  installSearchPluginFromFile: (path: string) =>
    invoke<SearchPluginInfo>("install_search_plugin_from_file", { path }),
  toggleSearchPlugin: (id: string, enabled: boolean) =>
    invoke<SearchPluginInfo[]>("toggle_search_plugin", { id, enabled }),
  removeSearchPlugin: (id: string) =>
    invoke<SearchPluginInfo[]>("remove_search_plugin", { id }),
  scanQbittorrentPlugins: () =>
    invoke<QbitImportCandidate[]>("scan_qbittorrent_plugins"),
  importQbittorrentPlugins: (filePaths: string[]) =>
    invoke<SearchPluginInfo[]>("import_qbittorrent_plugins", { filePaths }),
  checkSearchPluginUpdates: () =>
    invoke<PluginUpdateReport>("check_search_plugin_updates"),
  detectLocalTorznabServers: () =>
    invoke<LocalTorznabCandidate[]>("detect_local_torznab_servers"),
  searchTorrents: (params: {
    query: string;
    category: SearchCategory;
    engines?: string[] | null;
    checkCache?: boolean | null;
  }) => invoke<SearchResponse>("search_torrents", params),
  checkIndexersHealth: () =>
    invoke<IndexerHealthStatus[]>("check_indexers_health"),
  checkHashesCached: (hashes: string[]) =>
    invoke<Record<string, boolean>>("check_hashes_cached", { hashes }),

  // Cloud Debrid
  listCloudItems: (accountId?: string | null) =>
    invoke<CloudItem[]>("list_cloud_items", { accountId: accountId ?? null }),
  getCloudItemDetails: (
    itemId: string,
    kind: CloudItemKind,
    accountId?: string | null
  ) =>
    invoke<CloudItem>("get_cloud_item_details", {
      itemId,
      kind,
      accountId: accountId ?? null,
    }),
  addMagnet: (
    magnet: string,
    addOnlyIfCached = false,
    customName?: string | null
  ) =>
    invoke<AddTorrentResult>("add_magnet", {
      magnet,
      addOnlyIfCached,
      customName: customName ?? null,
    }),
  addTorrentFileBase64: (
    fileName: string,
    contentBase64: string,
    addOnlyIfCached = false
  ) =>
    invoke<AddTorrentResult>("add_torrent_file_base64", {
      fileName,
      contentBase64,
      addOnlyIfCached,
    }),
  addWebLink: (
    url: string,
    autoDownload = true,
    saveDir?: string | null,
    fetchSubtitles?: boolean | null
  ) =>
    invoke<QuickActionOutcome>("add_web_link", {
      url,
      autoDownload,
      saveDir: saveDir ?? null,
      fetchSubtitles: fetchSubtitles ?? null,
    }),
  controlCloudItem: (
    itemId: string,
    kind: CloudItemKind,
    action: TorrentAction,
    accountId?: string | null
  ) =>
    invoke<string>("control_cloud_item", {
      itemId,
      kind,
      action,
      accountId: accountId ?? null,
    }),
  getCloudDownloadLink: (
    itemId: string,
    fileId: string | null,
    kind: CloudItemKind,
    zip = false,
    accountId?: string | null
  ) =>
    invoke<string>("get_cloud_download_link", {
      itemId,
      fileId,
      kind,
      zip,
      accountId: accountId ?? null,
    }),
  sendAndDownload: (
    magnet: string,
    title: string | null,
    autoDownload: boolean,
    saveDir?: string | null,
    fetchSubtitles?: boolean | null
  ) =>
    invoke<QuickActionOutcome>("send_and_download", {
      magnet,
      title,
      autoDownload,
      saveDir: saveDir ?? null,
      fetchSubtitles: fetchSubtitles ?? null,
    }),
  downloadCloudFile: (params: {
    itemId: string;
    fileId: string | null;
    fileName: string | null;
    kind: CloudItemKind;
    zip?: boolean;
    accountId?: string | null;
    saveDir?: string | null;
    fetchSubtitles?: boolean | null;
    selectedFileIds?: string[] | null;
    relativePath?: string | null;
    rootFolder?: string | null;
    expectedMd5?: string | null;
  }) =>
    invoke<DownloadTask>("download_cloud_file", {
      itemId: params.itemId,
      fileId: params.fileId,
      fileName: params.fileName,
      kind: params.kind,
      zip: params.zip ?? false,
      accountId: params.accountId ?? null,
      saveDir: params.saveDir ?? null,
      fetchSubtitles: params.fetchSubtitles ?? null,
      selectedFileIds: params.selectedFileIds ?? null,
      relativePath: params.relativePath ?? null,
      rootFolder: params.rootFolder ?? null,
      expectedMd5: params.expectedMd5 ?? null,
    }),

  // Local Multi-Connection Downloader
  enqueueDirectDownload: (params: {
    url: string;
    name?: string | null;
    saveDir?: string | null;
    connections?: number | null;
    fetchSubtitles?: boolean | null;
  }) =>
    invoke<DownloadTask>("enqueue_direct_download", {
      url: params.url,
      name: params.name ?? null,
      saveDir: params.saveDir ?? null,
      connections: params.connections ?? null,
      fetchSubtitles: params.fetchSubtitles ?? null,
    }),
  getDownloadsSnapshot: () =>
    invoke<DownloadsSnapshot>("get_downloads_snapshot"),
  pauseDownload: (id: string) => invoke<void>("pause_download", { id }),
  resumeDownload: (id: string) => invoke<void>("resume_download", { id }),
  pauseAllDownloads: () => invoke<number>("pause_all_downloads"),
  resumeAllDownloads: () => invoke<number>("resume_all_downloads"),
  moveDownloadToTop: (id: string) => invoke<void>("move_download_to_top", { id }),
  setDownloadPriority: (id: string, priority: DownloadPriority) =>
    invoke<void>("set_download_priority", { id, priority }),
  reorderDownloads: (orderedIds: string[], activateIds: string[] = []) =>
    invoke<void>("reorder_downloads", { orderedIds, activateIds }),
  cancelDownload: (id: string) => invoke<void>("cancel_download", { id }),
  removeDownload: (id: string, deleteFile = false) =>
    invoke<void>("remove_download", { id, deleteFile }),
  clearCompletedDownloads: () => invoke<number>("clear_completed_downloads"),

  // Subtitles & AutoSync
  fetchSubtitlesForFile: (videoPath: string, taskId?: string | null) =>
    invoke<SubtitleFetchReport>("fetch_subtitles_for_file", {
      videoPath,
      taskId: taskId ?? null,
    }),
  listVideoSubtitles: (videoPath: string) =>
    invoke<ExistingSubtitleInfo[]>("list_video_subtitles", { videoPath }),
  resyncVideoSubtitles: (videoPath: string, taskId?: string | null) =>
    invoke<SubtitleFetchReport>("resync_video_subtitles", {
      videoPath,
      taskId: taskId ?? null,
    }),
  nudgeSubtitleFile: (subPath: string, offsetMs: number) =>
    invoke<string>("nudge_subtitle_file", { subPath, offsetMs }),
  syncSubtitlesToReference: (
    videoPath: string,
    referenceSubPath: string,
    taskId?: string | null
  ) =>
    invoke<SubtitleFetchReport>("sync_subtitles_to_reference", {
      videoPath,
      referenceSubPath,
      taskId: taskId ?? null,
    }),
  restoreSubtitleBackup: (subPath: string) =>
    invoke<string>("restore_subtitle_backup", { subPath }),
  checkFfmpegAvailable: () => invoke<boolean>("check_ffmpeg_available"),

  onDownloadsUpdate: (
    handler: (snapshot: DownloadsSnapshot) => void
  ): Promise<UnlistenFn> =>
    listen<DownloadsSnapshot>("downloads:update", (e) => handler(e.payload)),
  onDownloadCompleted: (
    handler: (evt: DownloadCompletedEvent) => void
  ): Promise<UnlistenFn> =>
    listen<DownloadCompletedEvent>("downloads:completed", (e) => handler(e.payload)),

  // Keychain, Remote ZIP, Watch List & Media Server (v0.7.0)
  isKeychainActive: () => invoke<boolean>("is_keychain_active"),
  listRemoteZip: (url: string) =>
    invoke<RemoteZipListing>("list_remote_zip", { url }),
  listCloudRemoteZip: (params: {
    itemId: string;
    fileId?: string | null;
    kind: CloudItemKind;
    zip?: boolean;
    accountId?: string | null;
  }) =>
    invoke<RemoteZipListing>("list_cloud_remote_zip", {
      itemId: params.itemId,
      fileId: params.fileId ?? null,
      kind: params.kind,
      zip: params.zip ?? false,
      accountId: params.accountId ?? null,
    }),
  downloadRemoteZipEntry: (params: {
    url: string;
    entry: RemoteZipEntry;
    saveDir?: string | null;
    preserveSubdirs?: boolean;
  }) =>
    invoke<string>("download_remote_zip_entry", {
      url: params.url,
      entry: params.entry,
      saveDir: params.saveDir ?? null,
      preserveSubdirs: params.preserveSubdirs ?? false,
    }),
  onRemoteZipProgress: (
    handler: (evt: RemoteZipProgressEvent) => void
  ): Promise<UnlistenFn> =>
    listen<RemoteZipProgressEvent>("remotezip:progress", (e) => handler(e.payload)),
  listWatchItems: () => invoke<WatchItem[]>("list_watch_items"),
  saveWatchItem: (params: {
    id?: string | null;
    query: string;
    category: SearchCategory;
    qualityFilter?: string;
    minSeeders?: number;
    autoAddCached?: boolean;
    enabled?: boolean;
  }) =>
    invoke<WatchItem>("save_watch_item", {
      id: params.id ?? null,
      query: params.query,
      category: params.category,
      qualityFilter: params.qualityFilter ?? "",
      minSeeders: params.minSeeders ?? 0,
      autoAddCached: params.autoAddCached ?? false,
      enabled: params.enabled ?? true,
    }),
  deleteWatchItem: (id: string) => invoke<void>("delete_watch_item", { id }),
  checkWatchItem: (id: string) =>
    invoke<WatchCheckSummary>("check_watch_item", { id }),
  checkAllWatchItems: () =>
    invoke<WatchCheckSummary>("check_all_watch_items"),
  onWatchListMatches: (
    handler: (summary: WatchCheckSummary) => void
  ): Promise<UnlistenFn> =>
    listen<WatchCheckSummary>("watchlist:matches", (e) => handler(e.payload)),

  // Browser Integration & Desktop Autostart
  getBrowserBridgeStatus: () =>
    invoke<BrowserBridgeStatus>("get_browser_bridge_status"),
  openBrowserExtensionFolder: (firefox = false) =>
    invoke<string>("open_browser_extension_folder", { firefox }),
  regenerateBrowserBridgeToken: () =>
    invoke<BrowserBridgeStatus>("regenerate_browser_bridge_token"),
  onBrowserCaptured: (
    handler: (evt: BrowserCapturedEvent) => void
  ): Promise<UnlistenFn> =>
    listen<BrowserCapturedEvent>("browser:captured", (e) => handler(e.payload)),
  onBrowserPairRequest: (
    handler: (evt: BrowserPairRequestEvent) => void
  ): Promise<UnlistenFn> =>
    listen<BrowserPairRequestEvent>("browser:pair-request", (e) => handler(e.payload)),
  respondBrowserPairRequest: (requestId: string, approve: boolean) =>
    invoke<boolean>("respond_browser_pair_request", { requestId, approve }),
  getAutostartEnabled: () => invoke<boolean>("get_autostart_enabled"),
  setAutostartEnabled: (enabled: boolean) =>
    invoke<boolean>("set_autostart_enabled", { enabled }),
  testMediaServerRescan: (kind: string, url: string, token: string) =>
    invoke<string>("test_media_server_rescan", { kind, url, token }),

  // Platform & Android Native Helpers
  getPlatformInfo: () => invoke<PlatformInfo>("get_platform_info"),
  requestAndroidStoragePermission: () =>
    invoke<void>("request_android_storage_permission"),
  requestAndroidNotificationPermission: () =>
    invoke<void>("request_android_notification_permission"),
  setAndroidThemeOled: (isOled: boolean) =>
    invoke<void>("set_android_theme_oled", { isOled }),

  // OS, Clipboard, Power & Native Dialogs
  readClipboardText: (manual = false) =>
    invoke<string | null>("read_clipboard_text", { manual }),
  triggerPowerAction: (action: "sleep" | "shutdown" | "cancel_shutdown") =>
    invoke<string>("trigger_power_action", { action }),
  quitApp: () => invoke<void>("quit_app"),
  showMainWindow: () => invoke<void>("show_main_window"),
  getAppVersion: async (): Promise<string | null> => {
    try {
      return await getVersion();
    } catch {
      return null;
    }
  },
  openExternalUrl: async (url: string): Promise<void> => {
    try {
      await openUrl(url);
      return;
    } catch {
      // Browser preview fallback
    }
    window.open(url, "_blank", "noopener,noreferrer");
  },
  revealInFolder: (path: string) => invoke<void>("reveal_in_folder", { path }),
  openFilePath: (path: string) => invoke<void>("open_file_path", { path }),
  streamUrl: (url: string, subtitlePaths?: string[] | null, title?: string | null) =>
    invoke<string>("stream_url", {
      url,
      subtitlePaths: subtitlePaths ?? null,
      title: title ?? null,
    }),
  prepareStreamSubtitles: (title: string) =>
    invoke<string[]>("prepare_stream_subtitles", { title }),

  // Diagnostics, Disk Preflight, Events, HatchZip, Checksums, Backup & Associations
  getDebugReport: (includeFilenames = false) =>
    invoke<string>("get_debug_report", { includeFilenames }),
  clearDiagnosticLogs: () => invoke<void>("clear_diagnostic_logs"),
  checkDiskSpace: (dir: string, neededBytes = 0) =>
    invoke<DiskSpaceInfo | null>("check_disk_space", { dir, neededBytes }),
  getDownloadEvents: (id: string) =>
    invoke<DownloadEvent[]>("get_download_events", { id }),
  getHatchZipStatus: () => invoke<HatchZipStatus>("get_hatchzip_status"),
  extractDownloadArchive: (id: string, password?: string | null) =>
    invoke<string>("extract_download_archive", { id, password: password ?? null }),
  verifyFileChecksum: (path: string, algorithm: "sha256" | "md5", expected?: string | null) =>
    invoke<ChecksumResult>("verify_file_checksum", {
      path,
      algorithm,
      expected: expected ?? null,
    }),
  verifyDownloadIntegrity: (id: string) =>
    invoke<ChecksumResult>("verify_download_integrity", { id }),
  exportSettingsBundle: (includeApiKeys = false) =>
    invoke<string>("export_settings_bundle", { includeApiKeys }),
  importSettingsBundle: (json: string) =>
    invoke<SettingsImportSummary>("import_settings_bundle", { json }),
  getProtocolAssociations: () =>
    invoke<ProtocolAssociationStatus>("get_protocol_associations"),
  setProtocolAssociations: (enabled: boolean) =>
    invoke<ProtocolAssociationStatus>("set_protocol_associations", { enabled }),
  takePendingIntake: () => invoke<ExternalIntake[]>("take_pending_intake"),
  onExternalIntake: (
    handler: (items: ExternalIntake[]) => void
  ): Promise<UnlistenFn> =>
    listen<ExternalIntake[]>("app:external-intake", (e) => handler(e.payload)),
  writeTextFile: (path: string, content: string) =>
    invoke<void>("write_text_file", { path, content }),
  readTextFile: (path: string) => invoke<string>("read_text_file", { path }),
  shareText: (title: string, text: string) =>
    invoke<void>("share_text", { title, text }),
  copyText: async (text: string): Promise<void> => {
    try {
      await invoke<void>("copy_to_clipboard", { text });
      return;
    } catch {
      // Desktop uses navigator.clipboard (with fallback textarea if WebView denies API)
    }
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return;
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    document.body.removeChild(ta);
  },

  pickSaveTextFile: async (
    defaultName: string,
    filterName: string,
    ext: string
  ): Promise<string | null> => {
    const selected = await save({
      defaultPath: defaultName,
      filters: [{ name: filterName, extensions: [ext] }],
    });
    return typeof selected === "string" ? selected : null;
  },

  pickJsonFile: async (): Promise<string | null> => {
    const selected = await open({
      directory: false,
      multiple: false,
      title: "Select DebridRelay Backup JSON",
      filters: [{ name: "JSON Backup", extensions: ["json"] }],
    });
    return typeof selected === "string" ? selected : null;
  },

  pickFolder: async (defaultPath?: string): Promise<string | null> => {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath,
      title: "Select Download Folder",
    });
    return typeof selected === "string" ? selected : null;
  },

  pickExecutable: async (): Promise<string | null> => {
    const selected = await open({
      directory: false,
      multiple: false,
      title: "Select Media Player Executable (e.g. vlc.exe or mpv.exe)",
      filters: [{ name: "Executable", extensions: ["exe", "app", "sh"] }],
    });
    return typeof selected === "string" ? selected : null;
  },

  pickPluginFiles: async (): Promise<string[]> => {
    const selected = await open({
      directory: false,
      multiple: true,
      title: "Select qBittorrent Search Plugin (.py)",
      filters: [{ name: "Python Search Plugin", extensions: ["py"] }],
    });
    if (Array.isArray(selected)) {
      return selected.filter((s): s is string => typeof s === "string");
    }
    return typeof selected === "string" ? [selected] : [];
  },

  pickVideoFile: async (): Promise<string | null> => {
    const selected = await open({
      directory: false,
      multiple: false,
      title: "Select Movie or Anime Video File for Subtitles",
      filters: [
        {
          name: "Video Files",
          extensions: ["mkv", "mp4", "avi", "mov", "m4v", "webm", "ts", "wmv"],
        },
      ],
    });
    return typeof selected === "string" ? selected : null;
  },
};
