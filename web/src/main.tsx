import { StrictMode, useEffect, useLayoutEffect, useRef } from "react";
import { createRoot } from "react-dom/client";
import { ActivityPage } from "./admin/activity/ActivityPage";
import { PeoplePage } from "./admin/PeoplePage";
import { CastBar } from "./cast/CastBar";
import { DownloadsPage } from "./downloads/DownloadsPage";
import { ExplorePage } from "./explore/ExplorePage";
import { Home } from "./home/Home";
import "./index.css";
import { loadAccount, useAccount, useUser } from "./lib/account";
import { loadBrand } from "./lib/brand";
import { loadCatalog, retryCatalog, useCatalog } from "./lib/catalog";
import { useJobs } from "./lib/jobs";
import { useRemote } from "./lib/remote";
import { isTv } from "./lib/tv";
import { Player, playerKey } from "./player/Player";
import { TitlePlayer } from "./player/TitlePlayer";
import { homePath, Link, navigate, useRoute } from "./router";
import { SearchPage } from "./search/SearchPage";
import { TitlePage } from "./titles/TitlePage";
import { Button } from "./ui/Button";
import { ChoosePassword } from "./ui/PasswordForm";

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
      return role === "admin" ? <ActivityPage person={route.person} range={route.range} /> : <Away />;
    case "people":
      return role === "admin" ? <PeoplePage /> : <Away />;
    case "missing":
      return (
        <main className="mx-auto flex min-h-dvh max-w-4xl flex-col items-start justify-center gap-2 px-page">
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
        <main className="mx-auto flex min-h-dvh max-w-4xl flex-col items-start justify-center gap-2 px-page">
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
          <App />
          <CastBar />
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
