export type Tab = 'home' | 'insights' | 'loans' | 'assistant';

export interface TabDef {
  id: Tab;
  label: string;
}

export const TABS: TabDef[] = [
  { id: 'home', label: 'Home' },
  { id: 'insights', label: 'Insights' },
  { id: 'loans', label: 'Loans' },
  { id: 'assistant', label: 'Assistant' },
];
