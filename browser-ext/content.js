(() => {
  const ENDPOINT = "http://127.0.0.1:17420/youtube";
  let lastWasActive = false;
  let lastSentAt = 0;
  let lastSig = "";
  let ytEnabled = true;

  if (typeof chrome !== "undefined" && chrome.storage?.local) {
    chrome.storage.local.get({ ytEnabled: true }, (data) => {
      ytEnabled = data.ytEnabled;
      if (ytEnabled) send(true);
    });
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area === "local" && changes.ytEnabled) {
        ytEnabled = changes.ytEnabled.newValue;
        lastSig = "";
        send(true);
      }
    });
  }

  function getActiveVideo(isShorts) {
    if (isShorts) {
      const activeReel = document.querySelector("ytd-reel-video-renderer[is-active]");
      const reelVid = activeReel?.querySelector("video");
      if (reelVid) return reelVid;
    }
    return document.querySelector("video");
  }

  function getInfo() {
    if (!ytEnabled) return { active: false };
    const params = new URLSearchParams(location.search);
    let videoId = null;
    let isShorts = false;

    if (location.pathname === "/watch") {
      videoId = params.get("v");
    } else if (location.pathname.startsWith("/shorts/")) {
      const seg = location.pathname.slice("/shorts/".length).split("/")[0];
      if (seg) {
        videoId = seg;
        isShorts = true;
      }
    }
    if (!videoId) return { active: false };

    const activeReel = isShorts
      ? document.querySelector("ytd-reel-video-renderer[is-active]")
      : null;
    const video = getActiveVideo(isShorts);

    let titleEl = null;
    let channelEl = null;
    if (isShorts) {
      const root = activeReel || document;
      titleEl =
        root.querySelector("yt-shorts-video-title-view-model h2") ||
        root.querySelector("h2.ytShortsVideoTitleViewModelShortsVideoTitle") ||
        root.querySelector("ytd-reel-player-header-renderer h2") ||
        root.querySelector("#overlay h2");
      channelEl =
        root.querySelector("yt-reel-channel-bar-view-model a") ||
        root.querySelector("ytd-channel-name a") ||
        root.querySelector("#channel-name a");
    } else {
      titleEl =
        document.querySelector("ytd-watch-metadata h1 yt-formatted-string") ||
        document.querySelector("h1.title yt-formatted-string");
      channelEl =
        document.querySelector("ytd-watch-metadata ytd-channel-name a") ||
        document.querySelector("#owner #channel-name a");
    }

    let title = (titleEl?.textContent || document.title || "").trim();
    title = title.replace(/^\(\d+\)\s*/, "").replace(/\s*-\s*YouTube\s*$/, "").trim();
    if (!title) title = isShorts ? "YouTube Shorts" : "YouTube";

    let channel = (channelEl?.textContent || "").trim();
    if (!channel) channel = isShorts ? "YouTube Shorts" : "YouTube";
    else if (isShorts && !channel.toLowerCase().includes("shorts")) {
      channel = `${channel} (Shorts)`;
    }

    return {
      active: true,
      videoId,
      title,
      channel,
      currentTime: video && Number.isFinite(video.currentTime) ? Math.floor(video.currentTime) : 0,
      duration: video && Number.isFinite(video.duration) ? Math.floor(video.duration) : 0,
      paused: video ? video.paused : false
    };
  }

  async function send(force = false) {
    const info = getInfo();
    if (!info.active) {
      if (!lastWasActive && !force) return;
      lastWasActive = false;
      lastSig = "";
    } else {
      lastWasActive = true;
      const now = Date.now();
      const sig = `${info.videoId}|${info.paused}|${info.title}`;
      if (!force && sig === lastSig && now - lastSentAt < 6000) return;
      lastSig = sig;
      lastSentAt = now;
    }

    try {
      await fetch(ENDPOINT, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(info)
      });
    } catch (_) {}
  }

  const hookVideo = () => {
    const isShorts = location.pathname.startsWith("/shorts/");
    const v = getActiveVideo(isShorts);
    if (v && !v.__dpHooked) {
      v.__dpHooked = true;
      ["play", "pause", "seeked"].forEach((ev) => v.addEventListener(ev, () => send(true)));
    }
  };

  send(true);
  setInterval(() => {
    hookVideo();
    send(false);
  }, 2000);
  document.addEventListener("visibilitychange", () => send(true));
  window.addEventListener("yt-navigate-finish", () => {
    hookVideo();
    setTimeout(() => send(true), 600);
  });
})();
