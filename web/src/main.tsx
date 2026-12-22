import { lazy, StrictMode, Suspense, useEffect, useLayoutEffect, useRef } from "react";
import { createRoot } from "react-dom/client";
import { CastBar } from "./cast/CastBar";
import { Home } from "./home/Home";
import "./index.css";
import { loadAccount, useAccount, useUser } from "./lib/account";
import { loadBrand } from "./lib/brand";
import { loadCatalog, retryCatalog, useCatalog } from "./lib/catalog";
import { useJobs } from "./lib/jobs";
import { useRemote } from "./lib/remote";
import { isTv } from "./lib/tv";
import { playerKey } from "./player/links";
import { homePath, Link, navigate, useRoute } from "./router";
import { Button } from "./ui/Button";
import { ChoosePassword } from "./ui/PasswordForm";
import { Spinner } from "./ui/Spinner";

const AnalyticsPage = lazy(() => import("./admin/analytics/AnalyticsPage").then((m) => ({ default: m.AnalyticsPage })));
const PlayedPage = lazy(() => import("./admin/analytics/PlayedPage").then((m) => ({ default: m.PlayedPage })));
const PlayingPage = lazy(() => import("./admin/analytics/PlayingPage").then((m) => ({ default: m.PlayingPage })));
const ScreensPage = lazy(() => import("./admin/analytics/ScreensPage").then((m) => ({ default: m.ScreensPage })));
const PeoplePage = lazy(() => import("./admin/PeoplePage").then((m) => ({ default: m.PeoplePage })));
const DownloadsPage = lazy(() => import("./downloads/DownloadsPage").then((m) => ({ default: m.DownloadsPage })));
const ExplorePage = lazy(() => import("./explore/ExplorePage").then((m) => ({ default: m.ExplorePage })));
const Player = lazy(() => import("./player/Player").then((m) => ({ default: m.Player })));
const TitlePlayer = lazy(() => import("./player/TitlePlayer").then((m) => ({ default: m.TitlePlayer })));
const SearchPage = lazy(() => import("./search/SearchPage").then((m) => ({ default: m.SearchPage })));
const TitlePage = lazy(() => import("./titles/TitlePage").then((m) => ({ default: m.TitlePage })));

/** Takes a viewer from an admin's page to search before the page draws. */
function Away() {
  useLayoutEffect(() => navigate(homePath(), { replace: true }), []);
  return null;
}

function App() {
  const route = useRoute();
  const { role } = useUser();
  const catalog = useCatalog();
  const { link } = useJobs();
  const previousLink = useRef(link);
  useRemote(route);
  useEffect(() => {
    void loadCatalog();
  }, []);
  useEffect(() => {
    const came = previousLink.current !== "live" && link === "live";
    previousLink.current = link;
    if (came && catalog.status === "failed") void retryCatalog();
  }, [link, catalog.status]);
  switch (route.page) {
    case "home":
      return <Home query={route.query} openSearch={route.openSearch} />;
    case "explore":
      return <ExplorePage filter={route.filter} />;
    case "title":
      return <TitlePage key={route.id} id={route.id} season={route.season} sources={route.sources} />;
    case "play":
      return <TitlePlayer key={`${route.video}:${route.source}`} video={route.video} source={route.source} />;
    case "torrents":
      return <SearchPage query={route.query} everything={route.everything} />;
    case "watch":
      return (
        <Player key={playerKey(route.ref, route.file)} target={route.ref} file={route.file} choose={route.choose} />
      );
    case "downloads":
      return role === "admin" ? <DownloadsPage user={route.user} /> : <Away />;
    case "admin":
      return role === "admin" ? <AnalyticsPage range={route.range} plays={route.plays} /> : <Away />;
    case "playing":
      return role === "admin" ? <PlayingPage query={route.query} kind={route.kind} /> : <Away />;
    case "played":
      return role === "admin" ? <PlayedPage range={route.range} query={route.query} /> : <Away />;
    case "screens":
      return role === "admin" ? <ScreensPage query={route.query} /> : <Away />;
    case "people":
      return role === "admin" ? <PeoplePage /> : <Away />;
    case "missing":
      return (
        <main className="shell flex min-h-dvh flex-col items-start justify-center gap-2">
          <h1 className="text-lg font-medium text-ink">There is no page here</h1>
          <Link href="/" className="relative hit-area rounded-sm text-sm text-action hover:text-ink">
            Go to search
          </Link>
        </main>
      );
  }
}

/** Nothing loads before the engine says who is signed in. */
function Signed() {
  const account = useAccount();
  switch (account.state) {
    case "loading":
      return null;
    case "failed":
      return (
        <main className="shell flex min-h-dvh flex-col items-start justify-center gap-2">
          <h1 className="text-lg font-medium text-ink">{account.error.message}</h1>
          {account.error.hint && <p className="text-sm">{account.error.hint}</p>}
          <Button onClick={() => void loadAccount()} className="mt-2">
            Try again
          </Button>
        </main>
      );
    case "signed":
      if (account.user.must_change) return <ChoosePassword />;
      return (
        <>
          <Suspense
            fallback={
              <main className="shell flex min-h-dvh items-center justify-center">
                <Spinner />
              </main>
            }
          >
            <App />
          </Suspense>
          {account.features.cast && <CastBar />}
        </>
      );
  }
}

document.documentElement.toggleAttribute("data-tv", isTv());
void loadAccount().then(loadBrand);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Signed />
  </StrictMode>,
);
