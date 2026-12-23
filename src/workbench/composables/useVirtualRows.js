import { computed, onBeforeUnmount, ref, watch } from "vue";

/**
 * The rows of an evenly spaced list that are in view, with a few to spare on
 * either side. A list that has just become shorter is still scrolled to where
 * the browser is about to move it, so the place is measured from its new end.
 *
 * @returns {{ start: number, end: number }}
 */
export function rowsInView({ total, rowHeight, scrollTop, height, spare = 6 }) {
  const furthest = Math.max(0, total * rowHeight - height);
  const top = Math.min(Math.max(0, scrollTop), furthest);
  return {
    start: Math.max(0, Math.floor(top / rowHeight) - spare),
    end: Math.min(total, Math.ceil((top + height) / rowHeight) + spare),
  };
}

/**
 * Draws only the rows of a long list that are in view. The list keeps its full
 * height through the padding of the element around the rows.
 *
 * @param {import("vue").Ref<Array>} rows
 * @param {{ rowHeight: number, spare?: number }} options
 */
export function useVirtualRows(rows, { rowHeight, spare = 6 }) {
  const viewportRef = ref(null);
  const scrollTop = ref(0);
  const height = ref(360);

  const range = computed(() => rowsInView({
    total: rows.value.length,
    rowHeight,
    scrollTop: scrollTop.value,
    height: height.value,
    spare,
  }));
  const visibleRows = computed(() => rows.value.slice(range.value.start, range.value.end));
  const roomStyle = computed(() => ({
    paddingTop: `${range.value.start * rowHeight}px`,
    paddingBottom: `${(rows.value.length - range.value.end) * rowHeight}px`,
  }));

  function readScroll() {
    if (viewportRef.value) scrollTop.value = viewportRef.value.scrollTop;
  }

  let frame = 0;
  function onScroll() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      readScroll();
    });
  }

  function scrollToTop() {
    scrollTop.value = 0;
    if (viewportRef.value) viewportRef.value.scrollTop = 0;
  }

  let observer = null;
  watch(viewportRef, (element) => {
    observer?.disconnect();
    observer = null;
    if (!element) return;
    const measure = () => {
      height.value = element.clientHeight || height.value;
      readScroll();
    };
    measure();
    observer = new ResizeObserver(measure);
    observer.observe(element);
  }, { flush: "post" });

  onBeforeUnmount(() => {
    observer?.disconnect();
    if (frame) cancelAnimationFrame(frame);
  });

  return { viewportRef, visibleRows, roomStyle, onScroll, readScroll, scrollToTop };
}
