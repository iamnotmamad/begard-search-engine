import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App';
import './styles.css';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <div className="bg-shapes" aria-hidden="true">
      <svg viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice">
        <circle className="ln" cx="1210" cy="150" r="190" />
        <circle className="ln2" cx="1235" cy="150" r="260" />
        <circle className="ln" cx="110" cy="800" r="150" />
        <path className="ln" d="M-40 260 C 220 110, 430 420, 760 250 S 1230 60, 1500 250" />
        <path className="ln" d="M120 140 l38 66 h-76 z" />
        <path className="ln" d="M1060 560 l28 -48 l28 48 z" />
        <path className="ln" d="M1060 700 h72 M1096 664 v72" />
        <path className="ln2" d="M180 560 C 300 500, 360 640, 500 590" />
        <circle className="dot" cx="860" cy="78" r="5" />
        <circle className="dot" cx="980" cy="820" r="7" />
        <circle className="dot" cx="420" cy="650" r="4" />
        <circle className="dot" cx="1320" cy="500" r="4" />
      </svg>
    </div>
    <App />
  </StrictMode>,
);
