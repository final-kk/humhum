import { useCallback, useLayoutEffect, useRef, useState } from "react";

const bottomTolerance = 12;

function bottom(viewport: HTMLDivElement) {
  return Math.max(0, viewport.scrollHeight - viewport.clientHeight);
}

function hasSelection(viewport: HTMLDivElement) {
  const selection = window.getSelection();
  return Boolean(
    selection &&
      !selection.isCollapsed &&
      (viewport.contains(selection.anchorNode) || viewport.contains(selection.focusNode))
  );
}

export function useConversationScroll(sessionId: string | null | undefined) {
  const viewport = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [following, setFollowing] = useState(true);
  const followsLatest = useRef(true);
  const programmatic = useRef(false);
  const lastTop = useRef(0);

  const changeFollow = useCallback((value: boolean) => {
    if (followsLatest.current === value) return;
    followsLatest.current = value;
    setFollowing(value);
  }, []);

  const pause = useCallback(() => changeFollow(false), [changeFollow]);

  const followLatest = useCallback(() => {
    changeFollow(true);
    const element = viewport.current;
    if (!element) return;
    programmatic.current = true;
    element.scrollTop = element.dataset.empty === "true" ? 0 : bottom(element);
    lastTop.current = element.scrollTop;
    requestAnimationFrame(() => {
      programmatic.current = false;
    });
  }, [changeFollow]);

  useLayoutEffect(followLatest, [sessionId, followLatest]);

  useLayoutEffect(() => {
    const element = viewport.current;
    const transcript = content.current;
    if (!element || !transcript) return;
    const observer = new ResizeObserver(() => {
      if (element.dataset.empty === "true" || !followsLatest.current || hasSelection(element)) return;
      programmatic.current = true;
      element.scrollTop = bottom(element);
      lastTop.current = element.scrollTop;
      requestAnimationFrame(() => {
        programmatic.current = false;
      });
    });
    observer.observe(element);
    observer.observe(transcript);
    return () => observer.disconnect();
  }, []);

  const onScroll = useCallback(() => {
    const element = viewport.current;
    if (!element) return;
    const top = element.scrollTop;
    const end = bottom(element);
    if (programmatic.current) {
      lastTop.current = top;
      return;
    }
    if (top < lastTop.current - 4 && end - top > bottomTolerance) {
      pause();
    } else if (end - top <= bottomTolerance && !hasSelection(element)) {
      changeFollow(true);
    }
    lastTop.current = top;
  }, [changeFollow, pause]);

  return { viewport, content, following, pause, followLatest, onScroll };
}
