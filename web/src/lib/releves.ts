// Saisie des profils d'import et des règles de suggestion, lecture des rangs à confirmer (module
// pur, testé sous `node --test`). L'interface met en forme le corps ; le serveur valide le profil
// (encodage, délimiteur, date sans année, colonnes de montant…) et la règle (expression linéaire
// bornée) et refuse ce qui ne va pas : ces contrôles ne servent qu'à ne pas envoyer un corps vide.

import type {
	ChampColonne,
	Colonne,
	DefinitionRegle,
	LigneReleve,
	ModeLibelle,
	ProfilReleve,
	SensRegle
} from './api/releves.ts';
import { CHAMPS_COLONNES } from './api/releves.ts';
import type { Regional } from './regional.ts';
import { lireUuid } from './api/types.ts';
import { diagnostiquerMontantSigne } from './releves-montants.ts';

/** Colonne saisie : un nombre entier est un rang (0 = première colonne), tout autre texte un titre. */
export function lireColonne(saisie: string): Colonne | undefined {
	const t = saisie.trim();
	if (t === '') return undefined;
	return /^\d{1,3}$/.test(t) ? Number.parseInt(t, 10) : t;
}

export function colonneEnSaisie(c: Colonne | undefined): string {
	return c === undefined ? '' : String(c);
}

export type ModeMontant = 'signe' | 'debit_credit';

export interface SaisieProfil {
	nom: string;
	encodage: string;
	delimiteur: string;
	guillemet: string;
	lignesEntete: string;
	lignesPied: string;
	formatDate: string;
	separateurDecimal: string;
	separateurMilliers: string;
	signeInverse: boolean;
	modeMontant: ModeMontant;
	colonnes: Record<ChampColonne, string>;
}

export const SAISIE_PROFIL_VIDE: Readonly<SaisieProfil> = {
	nom: '',
	encodage: 'utf-8',
	delimiteur: '',
	guillemet: '"',
	lignesEntete: '1',
	lignesPied: '0',
	formatDate: '',
	separateurDecimal: '',
	separateurMilliers: '',
	signeInverse: false,
	modeMontant: 'signe',
	colonnes: {
		date: '',
		date_valeur: '',
		libelle: '',
		reference: '',
		montant: '',
		debit: '',
		credit: '',
		solde: '',
		devise: '',
		identifiant_transaction: ''
	}
};

export type ProblemeProfil =
	| 'nom_vide'
	| 'delimiteur'
	| 'format_date'
	| 'separateur_decimal'
	| 'colonne_date'
	| 'colonne_montant'
	| 'colonnes_debit_credit'
	| 'lignes_entete'
	| 'lignes_pied';

const entierPositif = (s: string): number | null =>
	/^\d{1,4}$/.test(s.trim()) ? Number.parseInt(s.trim(), 10) : null;

/**
 * Profil et nom prêts à envoyer, ou les problèmes de saisie. Aucun défaut n'est inventé pour le
 * délimiteur, le format de date ou le séparateur décimal : ce sont des choix de l'utilisateur sur
 * son fichier (jamais la locale du navigateur ni du serveur).
 */
export function profilDepuisSaisie(
	s: SaisieProfil
): { ok: true; nom: string; profil: ProfilReleve } | { ok: false; problemes: ProblemeProfil[] } {
	const problemes: ProblemeProfil[] = [];
	if (s.nom.trim() === '') problemes.push('nom_vide');
	if ([...s.delimiteur].length !== 1) problemes.push('delimiteur');
	if (s.formatDate.trim() === '') problemes.push('format_date');
	if ([...s.separateurDecimal].length !== 1) problemes.push('separateur_decimal');
	const entete = entierPositif(s.lignesEntete);
	const pied = entierPositif(s.lignesPied);
	if (entete === null) problemes.push('lignes_entete');
	if (pied === null) problemes.push('lignes_pied');
	const colonnes: Record<string, Colonne> = {};
	for (const champ of CHAMPS_COLONNES) {
		const c = lireColonne(s.colonnes[champ]);
		if (c === undefined) continue;
		if (champ === 'montant' && s.modeMontant !== 'signe') continue;
		if ((champ === 'debit' || champ === 'credit') && s.modeMontant !== 'debit_credit') continue;
		colonnes[champ] = c;
	}
	if (colonnes.date === undefined) problemes.push('colonne_date');
	if (s.modeMontant === 'signe' && colonnes.montant === undefined)
		problemes.push('colonne_montant');
	if (
		s.modeMontant === 'debit_credit' &&
		(colonnes.debit === undefined || colonnes.credit === undefined)
	) {
		problemes.push('colonnes_debit_credit');
	}
	if (problemes.length > 0 || entete === null || pied === null) return { ok: false, problemes };
	const profil: ProfilReleve = {
		encodage: s.encodage,
		delimiteur: s.delimiteur,
		guillemet: s.guillemet,
		lignes_entete: entete,
		lignes_pied: pied,
		format_date: s.formatDate.trim(),
		separateur_decimal: s.separateurDecimal,
		signe_inverse: s.signeInverse,
		colonnes: colonnes as unknown as ProfilReleve['colonnes']
	};
	if (s.separateurMilliers !== '') profil.separateur_milliers = s.separateurMilliers;
	return { ok: true, nom: s.nom.trim(), profil };
}

/** Pré-remplit la saisie d'une nouvelle version avec celle d'un profil existant. */
export function saisieDepuisProfil(nom: string, p: ProfilReleve): SaisieProfil {
	const colonnes = { ...SAISIE_PROFIL_VIDE.colonnes };
	for (const champ of CHAMPS_COLONNES) colonnes[champ] = colonneEnSaisie(p.colonnes[champ]);
	return {
		nom,
		encodage: p.encodage,
		delimiteur: p.delimiteur,
		guillemet: p.guillemet ?? '"',
		lignesEntete: String(p.lignes_entete ?? 0),
		lignesPied: String(p.lignes_pied ?? 0),
		formatDate: p.format_date,
		separateurDecimal: p.separateur_decimal,
		separateurMilliers: p.separateur_milliers ?? '',
		signeInverse: p.signe_inverse ?? false,
		modeMontant: p.colonnes.montant === undefined ? 'debit_credit' : 'signe',
		colonnes
	};
}

// --- Règles de suggestion ---------------------------------------------------------------------

export interface SaisieRegle {
	nom: string;
	rang: string;
	actif: boolean;
	compteTresorerie: string;
	sens: '' | SensRegle;
	montantMin: string;
	montantMax: string;
	modeLibelle: '' | ModeLibelle;
	valeurLibelle: string;
	compte: string;
	tiers: string;
	libelle: string;
}

export const SAISIE_REGLE_VIDE: Readonly<SaisieRegle> = {
	nom: '',
	rang: '1',
	actif: true,
	compteTresorerie: '',
	sens: '',
	montantMin: '',
	montantMax: '',
	modeLibelle: '',
	valeurLibelle: '',
	compte: '',
	tiers: '',
	libelle: ''
};

export type ProblemeRegle =
	'nom_vide' | 'rang' | 'compte_vide' | 'montant_min' | 'montant_max' | 'libelle_vide';

/** Montants de règle : signés (une sortie est négative), lus avec le format du dossier. */
export function regleDepuisSaisie(
	s: SaisieRegle,
	r: Regional
):
	| { ok: true; nom: string; rang: number; actif: boolean; regle: DefinitionRegle }
	| { ok: false; problemes: ProblemeRegle[] } {
	const problemes: ProblemeRegle[] = [];
	if (s.nom.trim() === '') problemes.push('nom_vide');
	const rang = entierPositif(s.rang);
	if (rang === null) problemes.push('rang');
	if (s.compte.trim() === '') problemes.push('compte_vide');
	const min = s.montantMin.trim() === '' ? null : diagnostiquerMontantSigne(s.montantMin, r);
	const max = s.montantMax.trim() === '' ? null : diagnostiquerMontantSigne(s.montantMax, r);
	if (min !== null && !min.ok) problemes.push('montant_min');
	if (max !== null && !max.ok) problemes.push('montant_max');
	if (s.modeLibelle !== '' && s.valeurLibelle.trim() === '') problemes.push('libelle_vide');
	if (problemes.length > 0 || rang === null) return { ok: false, problemes };
	const regle: DefinitionRegle = { effet: { compte: s.compte.trim() } };
	const treso = lireUuid(s.compteTresorerie);
	if (treso !== null) regle.compte_tresorerie = treso;
	if (s.sens !== '') regle.sens = s.sens;
	if (min?.ok) regle.montant_min = min.montant;
	if (max?.ok) regle.montant_max = max.montant;
	if (s.modeLibelle !== '') regle.libelle = { mode: s.modeLibelle, valeur: s.valeurLibelle.trim() };
	const tiers = lireUuid(s.tiers);
	if (tiers !== null) regle.effet.tiers = tiers;
	if (s.libelle.trim() !== '') regle.effet.libelle = s.libelle.trim();
	return { ok: true, nom: s.nom.trim(), rang, actif: s.actif, regle };
}

// --- Lignes -----------------------------------------------------------------------------------

/** Rangs physiques saisis (`12, 15 18`) : entiers positifs distincts, au plus `max` ; sinon `null`. */
export function lireRangs(saisie: string, max = 1000): number[] | null {
	const morceaux = saisie.split(/[\s,;]+/).filter((m) => m !== '');
	const rangs: number[] = [];
	for (const m of morceaux) {
		if (!/^\d{1,9}$/.test(m)) return null;
		const n = Number.parseInt(m, 10);
		if (n < 1) return null;
		if (!rangs.includes(n)) rangs.push(n);
	}
	return rangs.length > max ? null : rangs;
}

/** Ajoute une page de lignes à celles déjà lues, sans doublon d'identifiant, dans l'ordre du fichier. */
export function fusionnerLignesReleve(
	lues: readonly LigneReleve[],
	page: readonly LigneReleve[]
): LigneReleve[] {
	const vues = new Set(lues.map((l) => l.id));
	return [...lues, ...page.filter((l) => !vues.has(l.id))].sort((a, b) => a.ligne - b.ligne);
}

/** Lignes qu'une proposition par défaut retiendrait : sans proposition en cours. */
export const lignesAProposer = (lignes: readonly LigneReleve[]): LigneReleve[] =>
	lignes.filter((l) => l.statut === 'a_proposer');
