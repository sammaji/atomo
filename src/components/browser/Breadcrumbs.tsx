import { joinUri, parseUri, type VfsUri } from "../../lib/vfs";

interface BreadcrumbsProps {
  uri: VfsUri;
  onNavigate: (uri: VfsUri) => void;
}

export function Breadcrumbs({ uri, onNavigate }: BreadcrumbsProps) {
  const { scheme, authority, segments } = parseUri(uri);
  let acc = `${scheme}://${authority}/` as VfsUri;
  const crumbs: { label: string; uri: VfsUri }[] = [
    { label: authority ? `${scheme}://${authority}` : "/", uri: acc },
  ];
  for (const segment of segments) {
    acc = joinUri(acc, segment);
    crumbs.push({ label: segment, uri: acc });
  }

  return (
    <nav className="breadcrumbs">
      {crumbs.map((crumb, i) => (
        <span key={crumb.uri}>
          {i > 0 && <span className="breadcrumb-sep">/</span>}
          <button className="breadcrumb" onClick={() => onNavigate(crumb.uri)}>
            {crumb.label}
          </button>
        </span>
      ))}
    </nav>
  );
}
