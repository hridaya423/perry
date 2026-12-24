import localFont from 'next/font/local';
import { SITE, title, description, socialImage } from './release';
import './site.css';

const display = localFont({
  src: '../assets/fonts/inter-latin-wght-normal.woff2',
  weight: '100 900',
  variable: '--display',
});

const card = {
  title,
  description,
  images: [socialImage],
};
export const metadata = {
  metadataBase: new URL(SITE),
  title,
  description,
  authors: [{ name: 'Hridya Agrawal' }],
  alternates: { canonical: SITE },
  robots: 'index, follow, max-image-preview:large, max-snippet:-1',
  openGraph: { ...card, type: 'website', siteName: 'Perry', locale: 'en_US', url: SITE },
  twitter: { ...card, card: 'summary_large_image' },
};
export const viewport = { themeColor: '#000000', colorScheme: 'dark', viewportFit: 'cover' };

export default function Layout({ children }) {
  return (
    <html lang="en">
      <body id="top" className={display.variable}>
        {children}
      </body>
    </html>
  );
}
