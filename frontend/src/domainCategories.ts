/**
 * Built-in domain categorization (the category names follow Cloudflare One's list; nothing is fetched).
 * Maps well-known domains to their primary content/security category.
 * Uses suffix matching — e.g., "cdn.google.com" matches "google.com".
 *
 * Categories from: https://developers.cloudflare.com/cloudflare-one/traffic-policies/domain-categories/
 */

export interface DomainCategory {
  id: number;
  name: string;
  color: string;
}

/** Top-level categories with display colors */
export const CATEGORIES: Record<string, DomainCategory> = {
  ads: { id: 1, name: 'Ads', color: '#f5a623' },
  adult: { id: 2, name: 'Adult Themes', color: '#e74c3c' },
  business: { id: 3, name: 'Business & Economy', color: '#2ecc71' },
  education: { id: 6, name: 'Education', color: '#3498db' },
  entertainment: { id: 7, name: 'Entertainment', color: '#9b59b6' },
  gambling: { id: 8, name: 'Gambling', color: '#e67e22' },
  government: { id: 9, name: 'Government & Politics', color: '#1abc9c' },
  health: { id: 10, name: 'Health', color: '#27ae60' },
  communication: { id: 12, name: 'Internet Communication', color: '#006fff' },
  jobs: { id: 13, name: 'Job Search & Careers', color: '#16a085' },
  misc: { id: 15, name: 'Miscellaneous', color: '#95a5a6' },
  questionable: { id: 17, name: 'Questionable Content', color: '#c0392b' },
  realestate: { id: 18, name: 'Real Estate', color: '#8e44ad' },
  religion: { id: 19, name: 'Religion', color: '#d35400' },
  security_threats: { id: 21, name: 'Security Threats', color: '#f03d3d' },
  shopping: { id: 22, name: 'Shopping & Auctions', color: '#f39c12' },
  social: { id: 24, name: 'Society & Lifestyle', color: '#e91e63' },
  sports: { id: 25, name: 'Sports', color: '#4caf50' },
  technology: { id: 26, name: 'Technology', color: '#00b4d8' },
  travel: { id: 27, name: 'Travel', color: '#0097a7' },
  vehicles: { id: 28, name: 'Vehicles', color: '#607d8b' },
  weather: { id: 30, name: 'Weather', color: '#03a9f4' },
  streaming: { id: 164, name: 'Video Streaming', color: '#e50914' },
  gaming: { id: 100, name: 'Gaming', color: '#7c4dff' },
  social_networks: { id: 149, name: 'Social Networks', color: '#e91e63' },
  search: { id: 145, name: 'Search Engines', color: '#4285f4' },
  messaging: { id: 118, name: 'Messaging', color: '#25d366' },
  cdn: { id: 81, name: 'Content Servers', color: '#ff6f00' },
  ai: { id: 184, name: 'Artificial Intelligence', color: '#7c4dff' },
  dns: { id: 0, name: 'DNS Infrastructure', color: '#006fff' },
  email: { id: 168, name: 'Email', color: '#ea4335' },
  news: { id: 122, name: 'News & Media', color: '#1a73e8' },
  iot: { id: 0, name: 'IoT & Smart Home', color: '#00bcd4' },
  vpn: { id: 0, name: 'VPN & Proxy', color: '#ff5722' },
  music: { id: 121, name: 'Music', color: '#1db954' },
  cloud: { id: 0, name: 'Cloud Services', color: '#0078d4' },
  filehosting: { id: 95, name: 'File Sharing', color: '#ff9800' },
};

/**
 * Domain suffix → category key mapping.
 * Longest suffix match wins.
 */
const DOMAIN_MAP: [string, string][] = [
  // ── Adult ──
  ['pornhub.com', 'adult'],
  ['xvideos.com', 'adult'],
  ['xnxx.com', 'adult'],
  ['xhamster.com', 'adult'],
  ['redtube.com', 'adult'],
  ['youporn.com', 'adult'],
  ['brazzers.com', 'adult'],
  ['onlyfans.com', 'adult'],
  ['chaturbate.com', 'adult'],
  ['livejasmin.com', 'adult'],
  ['stripchat.com', 'adult'],
  ['bongacams.com', 'adult'],
  ['spankbang.com', 'adult'],
  ['eporner.com', 'adult'],
  ['tube8.com', 'adult'],
  ['youjizz.com', 'adult'],
  ['hentaihaven.xxx', 'adult'],
  ['rule34.xxx', 'adult'],
  ['fapello.com', 'adult'],

  // ── Ads & Tracking ──
  ['doubleclick.net', 'ads'],
  ['googlesyndication.com', 'ads'],
  ['googleadservices.com', 'ads'],
  ['googletagmanager.com', 'ads'],
  ['googletagservices.com', 'ads'],
  ['google-analytics.com', 'ads'],
  ['analytics.google.com', 'ads'],
  ['adnxs.com', 'ads'],
  ['adsrvr.org', 'ads'],
  ['facebook.net', 'ads'],
  ['criteo.com', 'ads'],
  ['scorecardresearch.com', 'ads'],
  ['taboola.com', 'ads'],
  ['outbrain.com', 'ads'],
  ['moatads.com', 'ads'],
  ['advertising.com', 'ads'],
  ['pubmatic.com', 'ads'],
  ['rubiconproject.com', 'ads'],
  ['openx.net', 'ads'],
  ['casalemedia.com', 'ads'],
  ['amplitude.com', 'ads'],
  ['mixpanel.com', 'ads'],
  ['segment.io', 'ads'],
  ['hotjar.com', 'ads'],
  ['newrelic.com', 'ads'],
  ['demdex.net', 'ads'],
  ['omtrdc.net', 'ads'],
  ['2mdn.net', 'ads'],

  // ── Search Engines ──
  ['google.com', 'search'],
  ['google.de', 'search'],
  ['google.co.uk', 'search'],
  ['googleapis.com', 'technology'],
  ['gstatic.com', 'cdn'],
  ['bing.com', 'search'],
  ['duckduckgo.com', 'search'],
  ['yahoo.com', 'search'],
  ['yandex.ru', 'search'],
  ['baidu.com', 'search'],
  ['brave.com', 'search'],
  ['ecosia.org', 'search'],
  ['startpage.com', 'search'],

  // ── Social Networks ──
  ['facebook.com', 'social_networks'],
  ['instagram.com', 'social_networks'],
  ['twitter.com', 'social_networks'],
  ['x.com', 'social_networks'],
  ['linkedin.com', 'social_networks'],
  ['reddit.com', 'social_networks'],
  ['pinterest.com', 'social_networks'],
  ['tiktok.com', 'social_networks'],
  ['snapchat.com', 'social_networks'],
  ['tumblr.com', 'social_networks'],
  ['mastodon.social', 'social_networks'],
  ['threads.net', 'social_networks'],
  ['bsky.app', 'social_networks'],
  ['fbcdn.net', 'social_networks'],
  ['twimg.com', 'social_networks'],
  ['cdninstagram.com', 'social_networks'],

  // ── Messaging ──
  ['whatsapp.com', 'messaging'],
  ['whatsapp.net', 'messaging'],
  ['telegram.org', 'messaging'],
  ['t.me', 'messaging'],
  ['signal.org', 'messaging'],
  ['discord.com', 'messaging'],
  ['discord.gg', 'messaging'],
  ['discordapp.com', 'messaging'],
  ['slack.com', 'messaging'],
  ['matrix.org', 'messaging'],
  ['element.io', 'messaging'],
  ['viber.com', 'messaging'],
  ['skype.com', 'messaging'],

  // ── Video Streaming ──
  ['youtube.com', 'streaming'],
  ['youtu.be', 'streaming'],
  ['ytimg.com', 'streaming'],
  ['googlevideo.com', 'streaming'],
  ['netflix.com', 'streaming'],
  ['nflxvideo.net', 'streaming'],
  ['nflxext.com', 'streaming'],
  ['nflximg.net', 'streaming'],
  ['disneyplus.com', 'streaming'],
  ['disney-plus.net', 'streaming'],
  ['hulu.com', 'streaming'],
  ['primevideo.com', 'streaming'],
  ['amazonvideo.com', 'streaming'],
  ['hbomax.com', 'streaming'],
  ['max.com', 'streaming'],
  ['twitch.tv', 'streaming'],
  ['twitchcdn.net', 'streaming'],
  ['jtvnw.net', 'streaming'],
  ['crunchyroll.com', 'streaming'],
  ['plex.tv', 'streaming'],
  ['plexapp.com', 'streaming'],
  ['roku.com', 'streaming'],
  ['vimeo.com', 'streaming'],
  ['dailymotion.com', 'streaming'],
  ['peacocktv.com', 'streaming'],
  ['paramountplus.com', 'streaming'],
  ['dazn.com', 'streaming'],

  // ── Music ──
  ['spotify.com', 'music'],
  ['scdn.co', 'music'],
  ['spotifycdn.com', 'music'],
  ['apple.com/music', 'music'],
  ['soundcloud.com', 'music'],
  ['tidal.com', 'music'],
  ['deezer.com', 'music'],
  ['pandora.com', 'music'],
  ['last.fm', 'music'],

  // ── Gaming ──
  ['steampowered.com', 'gaming'],
  ['steamcommunity.com', 'gaming'],
  ['steamstatic.com', 'gaming'],
  ['steamcontent.com', 'gaming'],
  ['valvesoftware.com', 'gaming'],
  ['epicgames.com', 'gaming'],
  ['unrealengine.com', 'gaming'],
  ['ea.com', 'gaming'],
  ['origin.com', 'gaming'],
  ['ubisoft.com', 'gaming'],
  ['blizzard.com', 'gaming'],
  ['battle.net', 'gaming'],
  ['riotgames.com', 'gaming'],
  ['leagueoflegends.com', 'gaming'],
  ['playstation.com', 'gaming'],
  ['playstation.net', 'gaming'],
  ['xbox.com', 'gaming'],
  ['xboxlive.com', 'gaming'],
  ['nintendo.com', 'gaming'],
  ['nintendoswitch.com', 'gaming'],
  ['gog.com', 'gaming'],
  ['roblox.com', 'gaming'],
  ['minecraft.net', 'gaming'],
  ['mojang.com', 'gaming'],
  ['overwolf.com', 'gaming'],
  ['curseforge.com', 'gaming'],

  // ── Technology / Developer ──
  ['github.com', 'technology'],
  ['github.io', 'technology'],
  ['githubusercontent.com', 'technology'],
  ['gitlab.com', 'technology'],
  ['stackoverflow.com', 'technology'],
  ['stackexchange.com', 'technology'],
  ['npmjs.com', 'technology'],
  ['docker.com', 'technology'],
  ['docker.io', 'technology'],
  ['pypi.org', 'technology'],
  ['nuget.org', 'technology'],
  ['crates.io', 'technology'],
  ['packagist.org', 'technology'],
  ['rubygems.org', 'technology'],
  ['archlinux.org', 'technology'],
  ['debian.org', 'technology'],
  ['ubuntu.com', 'technology'],
  ['fedoraproject.org', 'technology'],
  ['kernel.org', 'technology'],
  ['mozilla.org', 'technology'],
  ['mozilla.net', 'technology'],
  ['firefox.com', 'technology'],

  // ── AI ──
  ['openai.com', 'ai'],
  ['chatgpt.com', 'ai'],
  ['anthropic.com', 'ai'],
  ['claude.ai', 'ai'],
  ['gemini.google.com', 'ai'],
  ['bard.google.com', 'ai'],
  ['perplexity.ai', 'ai'],
  ['midjourney.com', 'ai'],
  ['stability.ai', 'ai'],
  ['huggingface.co', 'ai'],
  ['replicate.com', 'ai'],
  ['cohere.com', 'ai'],
  ['copilot.microsoft.com', 'ai'],

  // ── Cloud Services ──
  ['aws.amazon.com', 'cloud'],
  ['amazonaws.com', 'cloud'],
  ['azure.com', 'cloud'],
  ['azure.net', 'cloud'],
  ['microsoft.com', 'cloud'],
  ['office.com', 'cloud'],
  ['office365.com', 'cloud'],
  ['live.com', 'cloud'],
  ['microsoftonline.com', 'cloud'],
  ['windows.net', 'cloud'],
  ['windowsupdate.com', 'cloud'],
  ['google.cloud', 'cloud'],
  ['googlecloud.com', 'cloud'],
  ['digitalocean.com', 'cloud'],
  ['heroku.com', 'cloud'],
  ['vercel.app', 'cloud'],
  ['vercel.com', 'cloud'],
  ['netlify.com', 'cloud'],
  ['netlify.app', 'cloud'],
  ['fly.io', 'cloud'],
  ['render.com', 'cloud'],
  ['railway.app', 'cloud'],
  ['supabase.co', 'cloud'],
  ['firebase.google.com', 'cloud'],
  ['firebaseio.com', 'cloud'],

  // ── CDN / Content Servers ──
  ['cloudflare.com', 'cdn'],
  ['cloudflare-dns.com', 'cdn'],
  ['cdnjs.cloudflare.com', 'cdn'],
  ['akamai.net', 'cdn'],
  ['akamaized.net', 'cdn'],
  ['akamaihd.net', 'cdn'],
  ['edgekey.net', 'cdn'],
  ['edgesuite.net', 'cdn'],
  ['fastly.net', 'cdn'],
  ['fastlylb.net', 'cdn'],
  ['jsdelivr.net', 'cdn'],
  ['unpkg.com', 'cdn'],
  ['cdnjs.com', 'cdn'],
  ['bootstrapcdn.com', 'cdn'],
  ['cloudfront.net', 'cdn'],
  ['azureedge.net', 'cdn'],
  ['stackpath.com', 'cdn'],
  ['maxcdn.com', 'cdn'],
  ['imgix.net', 'cdn'],
  ['wp.com', 'cdn'],

  // ── DNS Infrastructure ──
  ['in-addr.arpa', 'dns'],
  ['ip6.arpa', 'dns'],
  ['root-servers.net', 'dns'],
  ['opendns.com', 'dns'],
  ['quad9.net', 'dns'],
  ['nextdns.io', 'dns'],
  ['adguard-dns.io', 'dns'],
  ['controld.com', 'dns'],
  ['dns.google', 'dns'],
  ['cloudflare-dns.com', 'dns'],
  ['one.one.one.one', 'dns'],

  // ── Email ──
  ['gmail.com', 'email'],
  ['outlook.com', 'email'],
  ['hotmail.com', 'email'],
  ['protonmail.com', 'email'],
  ['proton.me', 'email'],
  ['tutanota.com', 'email'],
  ['zoho.com', 'email'],
  ['mailgun.com', 'email'],
  ['sendgrid.com', 'email'],
  ['mailchimp.com', 'email'],

  // ── News & Media ──
  ['bbc.co.uk', 'news'],
  ['bbc.com', 'news'],
  ['cnn.com', 'news'],
  ['nytimes.com', 'news'],
  ['washingtonpost.com', 'news'],
  ['theguardian.com', 'news'],
  ['reuters.com', 'news'],
  ['apnews.com', 'news'],
  ['aljazeera.com', 'news'],
  ['foxnews.com', 'news'],
  ['nbcnews.com', 'news'],
  ['abcnews.go.com', 'news'],
  ['spiegel.de', 'news'],
  ['bild.de', 'news'],
  ['welt.de', 'news'],
  ['zeit.de', 'news'],
  ['faz.net', 'news'],
  ['tagesschau.de', 'news'],
  ['ard.de', 'news'],
  ['zdf.de', 'news'],
  ['bloomberg.com', 'news'],
  ['techcrunch.com', 'news'],
  ['theverge.com', 'news'],
  ['arstechnica.com', 'news'],
  ['wired.com', 'news'],

  // ── Shopping ──
  ['amazon.com', 'shopping'],
  ['amazon.de', 'shopping'],
  ['amazon.co.uk', 'shopping'],
  ['ebay.com', 'shopping'],
  ['ebay.de', 'shopping'],
  ['etsy.com', 'shopping'],
  ['aliexpress.com', 'shopping'],
  ['alibaba.com', 'shopping'],
  ['shopify.com', 'shopping'],
  ['walmart.com', 'shopping'],
  ['target.com', 'shopping'],
  ['bestbuy.com', 'shopping'],
  ['zalando.de', 'shopping'],
  ['otto.de', 'shopping'],
  ['idealo.de', 'shopping'],
  ['mediamarkt.de', 'shopping'],
  ['paypal.com', 'shopping'],
  ['stripe.com', 'shopping'],

  // ── IoT & Smart Home ──
  ['nest.com', 'iot'],
  ['ring.com', 'iot'],
  ['philips-hue.com', 'iot'],
  ['meethue.com', 'iot'],
  ['sonos.com', 'iot'],
  ['tuya.com', 'iot'],
  ['smartthings.com', 'iot'],
  ['home-assistant.io', 'iot'],
  ['hubitat.com', 'iot'],
  ['alexa.amazon.com', 'iot'],
  ['ifttt.com', 'iot'],
  ['wemo.com', 'iot'],
  ['tp-link.com', 'iot'],
  ['kasa-smart.com', 'iot'],
  ['ecobee.com', 'iot'],
  ['wyze.com', 'iot'],
  ['eufy.com', 'iot'],
  ['home.nest.com', 'iot'],

  // ── VPN & Proxy ──
  ['nordvpn.com', 'vpn'],
  ['expressvpn.com', 'vpn'],
  ['surfshark.com', 'vpn'],
  ['protonvpn.com', 'vpn'],
  ['mullvad.net', 'vpn'],
  ['privateinternetaccess.com', 'vpn'],
  ['wireguard.com', 'vpn'],
  ['tailscale.com', 'vpn'],
  ['zerotier.com', 'vpn'],
  ['torproject.org', 'vpn'],

  // ── Education ──
  ['wikipedia.org', 'education'],
  ['wikimedia.org', 'education'],
  ['khanacademy.org', 'education'],
  ['coursera.org', 'education'],
  ['udemy.com', 'education'],
  ['edx.org', 'education'],
  ['mit.edu', 'education'],
  ['stanford.edu', 'education'],
  ['harvard.edu', 'education'],
  ['duolingo.com', 'education'],

  // ── Health ──
  ['webmd.com', 'health'],
  ['mayoclinic.org', 'health'],
  ['healthline.com', 'health'],
  ['nih.gov', 'health'],
  ['who.int', 'health'],
  ['fitbit.com', 'health'],
  ['myfitnesspal.com', 'health'],
  ['strava.com', 'health'],

  // ── File Hosting ──
  ['dropbox.com', 'filehosting'],
  ['box.com', 'filehosting'],
  ['mega.nz', 'filehosting'],
  ['mediafire.com', 'filehosting'],
  ['wetransfer.com', 'filehosting'],
  ['drive.google.com', 'filehosting'],
  ['onedrive.live.com', 'filehosting'],
  ['icloud.com', 'filehosting'],

  // ── Entertainment (general) ──
  ['imdb.com', 'entertainment'],
  ['rottentomatoes.com', 'entertainment'],
  ['letterboxd.com', 'entertainment'],
  ['goodreads.com', 'entertainment'],

  // ── Weather ──
  ['weather.com', 'weather'],
  ['wunderground.com', 'weather'],
  ['accuweather.com', 'weather'],
  ['openweathermap.org', 'weather'],

  // ── Travel ──
  ['booking.com', 'travel'],
  ['airbnb.com', 'travel'],
  ['tripadvisor.com', 'travel'],
  ['expedia.com', 'travel'],
  ['kayak.com', 'travel'],
  ['skyscanner.com', 'travel'],
  ['google.com/maps', 'travel'],
  ['maps.google.com', 'travel'],
  ['flightradar24.com', 'travel'],

  // ── Sports ──
  ['espn.com', 'sports'],
  ['nfl.com', 'sports'],
  ['nba.com', 'sports'],
  ['fifa.com', 'sports'],
  ['uefa.com', 'sports'],
  ['mlb.com', 'sports'],
  ['premierleague.com', 'sports'],
  ['kicker.de', 'sports'],
  ['transfermarkt.de', 'sports'],

  // ── Business / Finance ──
  ['bloomberg.com', 'business'],
  ['reuters.com', 'business'],
  ['ft.com', 'business'],
  ['wsj.com', 'business'],
  ['coinbase.com', 'business'],
  ['binance.com', 'business'],
  ['tradingview.com', 'business'],
  ['robinhood.com', 'business'],

  // ── Apple ecosystem ──
  ['apple.com', 'technology'],
  ['icloud.com', 'cloud'],
  ['apple-dns.net', 'dns'],
  ['mzstatic.com', 'cdn'],
  ['apple-cloudkit.com', 'cloud'],
  ['cdn-apple.com', 'cdn'],
  ['itunes.apple.com', 'entertainment'],
  ['apps.apple.com', 'technology'],

  // ── Developer tools and package sources ──
  ['githubcopilot.com', 'ai'],
  ['ghcr.io', 'technology'],
  ['dev.to', 'news'],
  ['daily.dev', 'news'],

  // ── Internet infrastructure ──
  ['ntp.org', 'technology'],
  ['ripe.net', 'technology'],
  ['arin.net', 'technology'],
  ['apnic.net', 'technology'],
  ['icann.org', 'technology'],
  ['ietf.org', 'technology'],
  ['ipinfo.io', 'technology'],

  // ── Hosting and content delivery ──
  ['awsstatic.com', 'cloud'],
  ['a2z.com', 'cloud'],
  ['fastly.com', 'cdn'],
  ['b-cdn.net', 'cdn'],
  ['flagcdn.com', 'cdn'],

  // ── Other services ──
  ['redditspace.com', 'social_networks'],
  ['teamspeak-services.com', 'messaging'],
];

// Sort by domain length descending for longest-match-first
const SORTED_DOMAIN_MAP = DOMAIN_MAP.sort((a, b) => b[0].length - a[0].length);

/**
 * Categorize a domain by matching against known domain suffixes.
 * Returns the category key or null if uncategorized.
 */
export function categorizeDomain(domain: string): string | null {
  const lower = domain.toLowerCase();
  for (const [suffix, category] of SORTED_DOMAIN_MAP) {
    if (lower === suffix || lower.endsWith('.' + suffix)) {
      return category;
    }
  }
  return null;
}

/**
 * Get the DomainCategory object for a domain, or null.
 */
export function getDomainCategory(domain: string): DomainCategory | null {
  const key = categorizeDomain(domain);
  if (!key) return null;
  return CATEGORIES[key] ?? null;
}

/**
 * Returns all unique category names found across an array of domains.
 */
export function getActiveCategories(domains: string[]): string[] {
  const seen = new Set<string>();
  for (const d of domains) {
    const key = categorizeDomain(d);
    if (key) seen.add(key);
  }
  return [...seen].sort((a, b) => (CATEGORIES[a]?.name ?? '').localeCompare(CATEGORIES[b]?.name ?? ''));
}
