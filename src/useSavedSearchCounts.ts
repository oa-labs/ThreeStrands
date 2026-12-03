import { useCallback, useEffect, useRef, useState } from "react";
import { mailClient } from "./data/client";
import { logBackgroundFailure } from "./errors";
import type { SavedSearchView } from "./mailViews";

export function useSavedSearchCounts(views: SavedSearchView[]) {
  const [snapshot, setSnapshot] = useState<{ views: SavedSearchView[]; counts: Record<string, number> }>();
  const requestId = useRef(0);
  const latestViews = useRef(views);
  latestViews.current = views;

  const refreshSavedSearchCounts = useCallback(() => {
    const requestedViews = latestViews.current;
    if (requestedViews.length === 0) return;
    const request = ++requestId.current;
    void Promise.all(requestedViews.map(async ({ id, savedSearch }) => {
      try {
        const count = await mailClient.countSearchThreads(
          { query: savedSearch.query, includeArchived: !savedSearch.inboxOnly },
          savedSearch.messageFilters,
          savedSearch.accountId ?? undefined,
        );
        return [id, count] as const;
      } catch (error) {
        logBackgroundFailure("Saved search count refresh")(error);
        return null;
      }
    })).then((entries) => {
      if (request === requestId.current && requestedViews === latestViews.current) {
        setSnapshot({ views: requestedViews, counts: Object.fromEntries(entries.filter((entry) => entry !== null)) });
      }
    });
  }, []);

  useEffect(() => {
    refreshSavedSearchCounts();
    return () => { requestId.current += 1; };
  }, [views, refreshSavedSearchCounts]);

  return {
    savedSearchCounts: snapshot?.views === views ? snapshot.counts : undefined,
    refreshSavedSearchCounts,
  };
}
