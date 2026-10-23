/**
 * The app mark: an amber network hub on a slate tile, in the leardev colours.
 * public/favicon.svg is the one source of the drawing, so the sidebar and the browser tab never differ.
 */
export function AppLogo({ size = 24, className }: { size?: number; className?: string }) {
  return <img src="/favicon.svg" width={size} height={size} alt="" className={className} draggable={false} />;
}
