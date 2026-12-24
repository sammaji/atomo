export interface BannerError {
  id: string;
  code: string;
  message: string;
}

interface ErrorBannersProps {
  errors: BannerError[];
  onDismiss: (id: string) => void;
}

export function ErrorBanners({ errors, onDismiss }: ErrorBannersProps) {
  if (errors.length === 0) return null;
  return (
    <div className="error-banners">
      {errors.map((err) => (
        <div key={err.id} className="error-banner">
          <span>
            <strong>{err.code}</strong>: {err.message}
          </span>
          <button onClick={() => onDismiss(err.id)}>×</button>
        </div>
      ))}
    </div>
  );
}
