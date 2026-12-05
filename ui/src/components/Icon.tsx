/**
 * Icons drawn for Plume, in the spirit of the SF Symbols the Swift app used (same names), on a 20-point grid,
 * 1.5-point strokes with round ends. `fill` gives the filled variant (selected sidebar row).
 * Decorative by default (aria-hidden): the control that holds one carries the accessible name.
 */
import { useId, type CSSProperties } from 'react';

export type IconName =
  | 'house' | 'clock' | 'book' | 'quote' | 'pencil' | 'cap' | 'gear' | 'ecg'
  | 'moon' | 'sun' | 'search' | 'clear' | 'ellipsis' | 'filter' | 'copy' | 'return' | 'chevronUp' | 'chevronDown'
  | 'check' | 'checkCircle' | 'circle' | 'circleDotted' | 'warning' | 'minusCircle' | 'arrowRight' | 'appDashed'
  | 'xmark' | 'updown' | 'download';

interface Props {
  name: IconName;
  size?: number;
  fill?: boolean;
  className?: string;
  style?: CSSProperties;
}

/** A gear outline with n teeth, as a path (gearshape). */
function gear(cx: number, cy: number, rOut: number, rIn: number, teeth: number): string {
  const pts: string[] = [];
  const step = (Math.PI * 2) / teeth;
  for (let i = 0; i < teeth; i++) {
    const a = i * step - Math.PI / 2;
    const w = step * 0.2;
    const p = (r: number, ang: number) => `${(cx + r * Math.cos(ang)).toFixed(2)} ${(cy + r * Math.sin(ang)).toFixed(2)}`;
    pts.push(p(rIn, a - step / 2 + w * 0.6), p(rOut, a - w), p(rOut, a + w), p(rIn, a + step / 2 - w * 0.6));
  }
  return `M${pts.join(' L')} Z`;
}

const GEAR = gear(10, 10, 7.6, 5.9, 8);

export function Icon({ name, size = 16, fill = false, className, style }: Props) {
  const mask = useId();
  const common = {
    width: size,
    height: size,
    viewBox: '0 0 20 20',
    'aria-hidden': true as const,
    focusable: false as const,
    className: ['icon', className].filter(Boolean).join(' '),
    style,
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 1.5,
    strokeLinecap: 'round' as const,
    strokeLinejoin: 'round' as const,
  };
  /** Filled shape with details cut out of it (the SF "fill" variants). */
  const cut = (shape: React.ReactNode, holes: React.ReactNode) => (
    <svg {...common}>
      <defs>
        <mask id={mask}>
          <rect width="20" height="20" fill="white" />
          <g stroke="black" fill="black">{holes}</g>
        </mask>
      </defs>
      <g mask={`url(#${mask})`} fill="currentColor">{shape}</g>
    </svg>
  );

  switch (name) {
    case 'house':
      return fill
        ? cut(<path d="M3 9.2 10 3.2l7 6V16a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z" strokeWidth="1.2" />, <path d="M8.3 17v-4.6h3.4V17" stroke="none" />)
        : <svg {...common}><path d="M3.5 9.4 10 3.8l6.5 5.6" /><path d="M5 8.2v8.3h10V8.2" /><path d="M8.4 16.5v-4.2h3.2v4.2" /></svg>;
    case 'clock':
      return fill
        ? cut(<circle cx="10" cy="10" r="7.6" stroke="none" />, <path d="M10 5.8V10l2.8 1.8" fill="none" strokeWidth="1.6" />)
        : <svg {...common}><circle cx="10" cy="10" r="7" /><path d="M10 6v4l2.6 1.7" /></svg>;
    case 'book':
      return fill
        ? cut(<rect x="3.5" y="2.4" width="13" height="15.2" rx="2" stroke="none" />, <><path d="M6.2 2.4v15.2" fill="none" strokeWidth="1.1" /><path d="M9.2 12.2 11.3 6.5l2.1 5.7M9.9 10.4h2.8" fill="none" strokeWidth="1.3" /></>)
        : <svg {...common}><rect x="4" y="3" width="12" height="14" rx="1.6" /><path d="M6.6 3v14" strokeWidth="1.2" /><path d="M9.3 12.2 11.3 6.8l2 5.4M9.9 10.5h2.8" strokeWidth="1.2" /></svg>;
    case 'quote':
      return (
        <svg {...common}>
          <path d="M4 5.5c0-1 .6-1.6 1.4-1.8M4 5.6h1.3V7H4zM7.4 5.5c0-1 .6-1.6 1.4-1.8M7.4 5.6h1.3V7H7.4z" strokeWidth="1.2" fill={fill ? 'currentColor' : 'none'} />
          <path d="M11.5 5.5h5M3.5 10h13M3.5 14.5h13" />
        </svg>
      );
    case 'pencil':
      return <svg {...common}><path d="M4 14.8 13.6 5.2a1.4 1.4 0 0 1 2 2L6 16.8l-2.6.6z" fill={fill ? 'currentColor' : 'none'} /><path d="M3.5 17.5h13" /></svg>;
    case 'cap':
      return fill
        ? <svg {...common}><path d="M10 3.8 18 8l-8 4.2L2 8z" fill="currentColor" /><path d="M5.2 10v3.6c1.4 1.4 3 2 4.8 2s3.4-.6 4.8-2V10L10 12.5z" fill="currentColor" strokeWidth="1" /><path d="M17.5 8.4v4.4" /></svg>
        : <svg {...common}><path d="M10 4 18 8l-8 4L2 8z" /><path d="M5.3 9.7v3.9c1.4 1.4 3 2 4.7 2s3.3-.6 4.7-2V9.7" /><path d="M17.6 8.3v4.5" /></svg>;
    case 'gear':
      return fill
        ? cut(<path d={GEAR} stroke="none" />, <circle cx="10" cy="10" r="2.5" stroke="none" />)
        : <svg {...common}><path d={GEAR} strokeWidth="1.3" /><circle cx="10" cy="10" r="2.5" strokeWidth="1.3" /></svg>;
    case 'ecg':
      return <svg {...common}><path d="M2.5 10.5h3.2l1.6-3.8 2.6 8 2.3-10 1.7 5.8h3.6" strokeWidth={fill ? 1.8 : 1.5} /></svg>;
    case 'moon':
      return <svg {...common}><path d="M15.8 12.6A6.6 6.6 0 0 1 7.4 4.2a6.6 6.6 0 1 0 8.4 8.4z" /></svg>;
    case 'sun':
      return (
        <svg {...common}>
          <circle cx="10" cy="10" r="3.2" />
          <path d="M10 2.6v1.6M10 15.8v1.6M2.6 10h1.6M15.8 10h1.6M4.8 4.8l1.1 1.1M14.1 14.1l1.1 1.1M4.8 15.2l1.1-1.1M14.1 5.9l1.1-1.1" />
        </svg>
      );
    case 'search':
      return <svg {...common} strokeWidth={1.8}><circle cx="8.7" cy="8.7" r="5.2" /><path d="m12.6 12.6 4.2 4.2" /></svg>;
    case 'clear':
      return cut(<circle cx="10" cy="10" r="8" stroke="none" />, <path d="m7.2 7.2 5.6 5.6m0-5.6-5.6 5.6" fill="none" strokeWidth="1.7" />);
    case 'ellipsis':
      return <svg {...common}><circle cx="10" cy="10" r="7.4" /><g fill="currentColor" stroke="none"><circle cx="6.6" cy="10" r="1.05" /><circle cx="10" cy="10" r="1.05" /><circle cx="13.4" cy="10" r="1.05" /></g></svg>;
    case 'filter':
      return cut(<circle cx="10" cy="10" r="8" stroke="none" />, <path d="M6 7.4h8M7.5 10h5M9 12.6h2" fill="none" strokeWidth="1.5" />);
    case 'copy':
      return <svg {...common}><rect x="6.5" y="6" width="9.5" height="11.5" rx="1.8" /><path d="M4 13.5V4.8A1.8 1.8 0 0 1 5.8 3h7" /></svg>;
    case 'return':
      return <svg {...common}><path d="M16 4.5v5.2a2 2 0 0 1-2 2H4.5" /><path d="m8 8-3.5 3.7L8 15.4" /></svg>;
    case 'chevronUp':
      return <svg {...common} strokeWidth={2}><path d="m5.5 12.5 4.5-4.5 4.5 4.5" /></svg>;
    case 'chevronDown':
      return <svg {...common} strokeWidth={2}><path d="m5.5 8 4.5 4.5L14.5 8" /></svg>;
    case 'updown':
      return <svg {...common} strokeWidth={1.8}><path d="m6.5 7.6 3.5-3.4 3.5 3.4M6.5 12.4l3.5 3.4 3.5-3.4" /></svg>;
    case 'check':
      // pathLength 1: the styles can draw the stroke from its first point to its last (`.icon-draw`).
      return <svg {...common} strokeWidth={2.2}><path className="icon-draw" pathLength={1} d="m4.5 10.4 3.6 3.6 7.4-8" /></svg>;
    case 'checkCircle':
      return cut(<circle cx="10" cy="10" r="8" stroke="none" />, <path d="m6.4 10.2 2.5 2.5 4.8-5.2" fill="none" strokeWidth="1.8" />);
    case 'circle':
      return <svg {...common} strokeWidth={1.3}><circle cx="10" cy="10" r="7.6" /></svg>;
    case 'circleDotted':
      return <svg {...common} strokeWidth={1.6} strokeDasharray="0.1 3.2"><circle cx="10" cy="10" r="7.6" /></svg>;
    case 'warning':
      return cut(<path d="M8.6 3.3a1.6 1.6 0 0 1 2.8 0l6.4 11.4a1.6 1.6 0 0 1-1.4 2.4H3.6a1.6 1.6 0 0 1-1.4-2.4z" stroke="none" />, <><path d="M10 7.6v4" fill="none" strokeWidth="1.8" /><circle cx="10" cy="14.2" r="1" stroke="none" /></>);
    case 'minusCircle':
      return <svg {...common} strokeWidth={1.4}><circle cx="10" cy="10" r="7.4" /><path d="M6.6 10h6.8" /></svg>;
    case 'arrowRight':
      return <svg {...common} strokeWidth={1.8}><path d="M4 10h11.5M11 5.5l4.5 4.5-4.5 4.5" /></svg>;
    case 'appDashed':
      return <svg {...common} strokeWidth={1.2} strokeDasharray="2.2 2"><rect x="3" y="3" width="14" height="14" rx="3.6" /></svg>;
    case 'xmark':
      return <svg {...common} strokeWidth={2.4}><path d="m5.5 5.5 9 9m0-9-9 9" /></svg>;
    case 'download':
      return <svg {...common}><path d="M10 3.5v9M6.2 9 10 12.8 13.8 9M4 16.5h12" /></svg>;
  }
}

/**
 * Two icons in one place, one shown at a time: the second takes over when `on` is true (SF Symbols' « replace »).
 * The cell keeps the size of the larger one, so nothing around it moves.
 */
export function IconSwap({ a, b, on, size = 16, sizeB = size, className }: { a: IconName; b: IconName; on: boolean; size?: number; sizeB?: number; className?: string }) {
  return (
    <span className={['swap', className].filter(Boolean).join(' ')} data-on={on ? '' : undefined}>
      <Icon name={a} size={size} className="swap-a" />
      <Icon name={b} size={sizeB} className="swap-b" />
    </span>
  );
}
