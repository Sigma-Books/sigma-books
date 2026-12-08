// Éditions de tiers (balance âgée à une date, grand livre auxiliaire, balance auxiliaire, relevé de
// compte d'un tiers) : types, gardes, paramètres et appels des routes
// `…/dossiers/{dossier}/editions-tiers/…` (`crates/api/src/serveur/routes/editions_tiers.rs`, ADR
// 0033 points 4 et 5). Lectures seules.
//
// Le serveur calcule tout (tranches, résiduels, retards, soldes cumulés, totaux) et valide tout, y
// compris les bornes des tranches (422 `bornes_invalides`) : l'interface envoie ce qui est saisi et
// affiche les chaînes décimales exactes reçues, sans jamais les convertir en `number` (règles
// absolues 2 et 4). Les identifiants de tiers voyagent dans la requête à l'API, jamais les noms.

import { estDateIso } from '../dates.ts';
import { traduire, type Cle } from '../i18n/index.ts';
import type { ClientApi } from './client.ts';
import {
	estMontantChaine,
	FORMATS_BALANCE,
	lireListe,
	LISTE_MAX,
	MOTIF_COMPTE,
	verifierFiltre,
	type FormatBalance,
	type ModeEdition,
	type ProblemeFiltre
} from './editions.ts';
import { curseurOuNul, entier, estId, estObjet, tableauDe } from './gardes.ts';
import { lireUuid, type Garde, type Uuid } from './types.ts';

export type NatureEditionTiers = 'balance-agee' | 'grand-livre' | 'balance' | 'releve';
export type ContenuReleve = 'activite' | 'ouvertes';

export const NATURES_EDITION_TIERS: readonly NatureEditionTiers[] = [
	'balance-agee',
	'grand-livre',
	'balance',
	'releve'
];
export const CONTENUS_RELEVE: readonly ContenuReleve[] = ['activite', 'ouvertes'];

// --- Types de réponse --------------------------------------------------------------------------

export interface BrouillonsExclusTiers {
	desequilibres: number;
	illisibles: number;
}

/** Avertissement non bloquant : `lettrage_hors_perimetre` (nombre de liens concernés). */
export interface AvertissementEditionTiers {
	code: string;
	nombre: number;
}

export interface EnteteEditionTiers {
	/** Exercice des éditions sur une période ; `null` pour une édition à une date. */
	exercice: string | null;
	/** Premier jour lu : début de la période, ou du périmètre d'une édition à une date. */
	du: string;
	/** Date de l'édition (fin de la période). */
	au: string;
	mode: ModeEdition;
	brouillons_exclus: BrouillonsExclusTiers;
	/** Lignes sans tiers des comptes collectifs, écartées (information). */
	lignes_collectives_sans_tiers: number;
	avertissements: AvertissementEditionTiers[];
}

/** Provenance d'une ligne : écriture validée (identifiant, numéro) ou brouillard. */
export interface SourceLigneTiers {
	ecriture: Uuid | null;
	numero: string | null;
	position: number;
	provisoire: boolean;
}

export interface Tranche {
	nature: 'non_echu' | 'retard';
	/** Premier jour de retard (tranche de retard). */
	de: number | null;
	/** Dernier jour de retard ; absent pour la dernière tranche. */
	a: number | null;
}

export interface ColonneAgee {
	debit: string;
	credit: string;
}

export interface TotalAgee {
	colonnes: ColonneAgee[];
	soldes_debiteurs: string;
	soldes_crediteurs: string;
}

export interface CompteAge {
	compte: string;
	totaux: TotalAgee;
}

export interface LigneAgee extends SourceLigneTiers {
	date: string;
	echeance: string;
	retard_jours: number;
	/** Indice de la colonne (`colonnes`). */
	tranche: number;
	sens: 'debit' | 'credit';
	montant: string;
	residuel: string;
}

export interface TiersAge {
	compte: string;
	tiers: Uuid;
	colonnes: ColonneAgee[];
	solde: string;
	lignes: LigneAgee[];
}

export interface BalanceAgee extends EnteteEditionTiers {
	bornes: number[];
	colonnes: Tranche[];
	/** Totaux de toute la balance (débits et crédits jamais compensés). */
	totaux: TotalAgee;
	/** Totaux de chaque compte collectif (toute la balance). */
	comptes: CompteAge[];
	/** Page de tiers. */
	tiers: TiersAge[];
	suivant: string | null;
}

export interface LettreLigne {
	lettre: string;
	/** Lettrage dont une ligne est postérieure à la date de l'édition (il ne solde pas la ligne). */
	posterieure: boolean;
}

export const STATUTS_LIGNE = ['ouverte', 'partiellement_reglee', 'soldee'] as const;
export type StatutLigne = (typeof STATUTS_LIGNE)[number];

export interface LigneAuxiliaire extends SourceLigneTiers {
	date: string;
	journal: string;
	date_valeur_comptable: string | null;
	libelle: string;
	debit: string;
	credit: string;
	solde: string;
	echeance: string;
	residuel: string;
	statut: StatutLigne;
	lettres: LettreLigne[];
}

export interface BlocTiers {
	compte: string;
	tiers: Uuid;
	solde_ouverture: string;
	lignes: LigneAuxiliaire[];
	total_debit: string;
	total_credit: string;
	solde_final: string;
}

export interface GrandLivreAuxiliaire extends EnteteEditionTiers {
	blocs: BlocTiers[];
	suivant: string | null;
}

export interface Releve extends EnteteEditionTiers {
	/** Tiers résolu du relevé. */
	id: Uuid;
	contenu: ContenuReleve;
	/** Un bloc par compte collectif du tiers. */
	blocs: BlocTiers[];
	suivant: string | null;
}

export interface LigneBalanceAuxiliaire {
	compte: string;
	tiers: Uuid;
	valeurs: string[];
}

export interface TotauxCompte {
	compte: string;
	totaux: string[];
}

export interface BalanceAuxiliaire extends EnteteEditionTiers {
	format: FormatBalance;
	colonnes: string[];
	lignes: LigneBalanceAuxiliaire[];
	/** Totaux de toute la balance (soldes des tiers jamais compensés entre eux). */
	totaux: string[];
	totaux_comptes: TotauxCompte[];
	suivant: string | null;
}

export type EditionTiers =
	| { nature: 'balance-agee'; edition: BalanceAgee }
	| { nature: 'grand-livre'; edition: GrandLivreAuxiliaire }
	| { nature: 'balance'; edition: BalanceAuxiliaire }
	| { nature: 'releve'; edition: Releve };

// --- Gardes ------------------------------------------------------------------------------------

const montants = (o: Record<string, unknown>, champs: readonly string[]): boolean =>
	champs.every((c) => estMontantChaine(o[c]));
const chaineOuNul = (v: unknown): v is string | null => v === null || typeof v === 'string';
const texte = (v: unknown): v is string => typeof v === 'string';
const estTableauMontants = (v: unknown): v is string[] => tableauDe(v, estMontantChaine);
/** Entier positif ou nul (compteurs, jours) ; un retard peut être négatif (non échu). */
const entierOuNul = (v: unknown): v is number | null => v === null || entier(v);

const estExclus = (v: unknown): v is BrouillonsExclusTiers =>
	estObjet(v) && entier(v.desequilibres) && entier(v.illisibles);

const estAvertissement = (v: unknown): v is AvertissementEditionTiers =>
	estObjet(v) && typeof v.code === 'string' && /^[a-z0-9_]{1,64}$/.test(v.code) && entier(v.nombre);

const estEntete = (v: Record<string, unknown>): boolean =>
	chaineOuNul(v.exercice) &&
	texte(v.du) &&
	texte(v.au) &&
	(v.mode === 'definitif' || v.mode === 'provisoire') &&
	estExclus(v.brouillons_exclus) &&
	entier(v.lignes_collectives_sans_tiers) &&
	tableauDe(v.avertissements, estAvertissement);

const estSource = (o: Record<string, unknown>): boolean =>
	(o.ecriture === null || estId(o.ecriture)) &&
	chaineOuNul(o.numero) &&
	entier(o.position) &&
	typeof o.provisoire === 'boolean';

const estTranche = (v: unknown): v is Tranche =>
	estObjet(v) &&
	(v.nature === 'non_echu' || v.nature === 'retard') &&
	entierOuNul(v.de) &&
	entierOuNul(v.a);

const estColonneAgee = (v: unknown): v is ColonneAgee =>
	estObjet(v) && montants(v, ['debit', 'credit']);

const estTotalAgee =
	(largeur: number) =>
	(v: unknown): v is TotalAgee =>
		estObjet(v) &&
		montants(v, ['soldes_debiteurs', 'soldes_crediteurs']) &&
		tableauDe(v.colonnes, estColonneAgee) &&
		v.colonnes.length === largeur;

const estLigneAgee =
	(largeur: number) =>
	(v: unknown): v is LigneAgee =>
		estObjet(v) &&
		estSource(v) &&
		texte(v.date) &&
		texte(v.echeance) &&
		entier(v.retard_jours) &&
		entier(v.tranche) &&
		v.tranche >= 0 &&
		v.tranche < largeur &&
		(v.sens === 'debit' || v.sens === 'credit') &&
		montants(v, ['montant', 'residuel']);

const estTiersAge =
	(largeur: number) =>
	(v: unknown): v is TiersAge =>
		estObjet(v) &&
		texte(v.compte) &&
		estId(v.tiers) &&
		estMontantChaine(v.solde) &&
		tableauDe(v.colonnes, estColonneAgee) &&
		v.colonnes.length === largeur &&
		tableauDe(v.lignes, estLigneAgee(largeur));

export const estBalanceAgee: Garde<BalanceAgee> = (v): v is BalanceAgee => {
	if (!estObjet(v) || !estEntete(v) || !tableauDe(v.colonnes, estTranche)) return false;
	const largeur = v.colonnes.length;
	return (
		largeur >= 2 &&
		tableauDe(v.bornes, entier) &&
		v.bornes.length + 2 === largeur &&
		estTotalAgee(largeur)(v.totaux) &&
		tableauDe(
			v.comptes,
			(c): c is CompteAge => estObjet(c) && texte(c.compte) && estTotalAgee(largeur)(c.totaux)
		) &&
		tableauDe(v.tiers, estTiersAge(largeur)) &&
		curseurOuNul(v.suivant)
	);
};

const estLettre = (v: unknown): v is LettreLigne =>
	estObjet(v) && texte(v.lettre) && typeof v.posterieure === 'boolean';

const estLigneAuxiliaire = (v: unknown): v is LigneAuxiliaire =>
	estObjet(v) &&
	estSource(v) &&
	texte(v.date) &&
	texte(v.journal) &&
	chaineOuNul(v.date_valeur_comptable) &&
	texte(v.libelle) &&
	texte(v.echeance) &&
	montants(v, ['debit', 'credit', 'solde', 'residuel']) &&
	(STATUTS_LIGNE as readonly unknown[]).includes(v.statut) &&
	tableauDe(v.lettres, estLettre);

const estBloc = (v: unknown): v is BlocTiers =>
	estObjet(v) &&
	texte(v.compte) &&
	estId(v.tiers) &&
	montants(v, ['solde_ouverture', 'total_debit', 'total_credit', 'solde_final']) &&
	tableauDe(v.lignes, estLigneAuxiliaire);

export const estGrandLivreAuxiliaire: Garde<GrandLivreAuxiliaire> = (
	v
): v is GrandLivreAuxiliaire =>
	estObjet(v) && estEntete(v) && tableauDe(v.blocs, estBloc) && curseurOuNul(v.suivant);

export const estReleve: Garde<Releve> = (v): v is Releve =>
	estObjet(v) &&
	estEntete(v) &&
	estId(v.id) &&
	(v.contenu === 'activite' || v.contenu === 'ouvertes') &&
	tableauDe(v.blocs, estBloc) &&
	curseurOuNul(v.suivant);

export const estBalanceAuxiliaire: Garde<BalanceAuxiliaire> = (v): v is BalanceAuxiliaire => {
	if (!estObjet(v) || !estEntete(v)) return false;
	const format = v.format;
	if (!(FORMATS_BALANCE as readonly unknown[]).includes(format)) return false;
	return (
		tableauDe(v.colonnes, texte) &&
		v.colonnes.length === format &&
		tableauDe(
			v.lignes,
			(l): l is LigneBalanceAuxiliaire =>
				estObjet(l) &&
				texte(l.compte) &&
				estId(l.tiers) &&
				estTableauMontants(l.valeurs) &&
				l.valeurs.length === format
		) &&
		estTableauMontants(v.totaux) &&
		v.totaux.length === format &&
		tableauDe(
			v.totaux_comptes,
			(t): t is TotauxCompte =>
				estObjet(t) && texte(t.compte) && estTableauMontants(t.totaux) && t.totaux.length === format
		) &&
		curseurOuNul(v.suivant)
	);
};

// --- Filtre saisi à l'écran ----------------------------------------------------------------------

/** Filtre saisi (champs vides : valeur par défaut du serveur). */
export interface FiltreTiers {
	exercice: string;
	du: string;
	au: string;
	/** Date de la balance âgée et du relevé des lignes ouvertes. */
	date: string;
	mode: ModeEdition;
	/** Numéros séparés par des virgules ou des espaces. */
	comptes: string;
	/** Codes séparés par des virgules ou des espaces. */
	journaux: string;
	/** Identifiants des tiers retenus (vide : tous). */
	tiers: string[];
	format: FormatBalance;
	/** Bornes des tranches en jours, séparées par des virgules ; vide : bornes du serveur. */
	bornes: string;
	contenu: ContenuReleve;
	/** Tiers du relevé. */
	tiersReleve: string;
}

export const FILTRE_TIERS_VIDE: Readonly<FiltreTiers> = {
	exercice: '',
	du: '',
	au: '',
	date: '',
	mode: 'definitif',
	comptes: '',
	journaux: '',
	tiers: [],
	format: 6,
	bornes: '',
	contenu: 'activite',
	tiersReleve: ''
};

/** Copie d'un filtre (le filtre vide est partagé : jamais modifié en place). */
export const filtreTiersVide = (): FiltreTiers => ({ ...FILTRE_TIERS_VIDE, tiers: [] });

/**
 * Bornes saisies : entiers décimaux sans signe séparés par des virgules ou des espaces. Seule la
 * forme est contrôlée ; l'ordre, la positivité et le nombre des bornes sont décidés par le serveur
 * (422 `bornes_invalides`, ADR 0033, amendement du 2026-11-28), jamais devinés ici.
 */
export function lireBornes(saisie: string): number[] | null {
	// Pas de dédoublonnage : deux bornes égales sont envoyées telles quelles, le serveur les refuse.
	const elements = saisie.split(/[\s,;]+/).filter((x) => x !== '');
	const bornes: number[] = [];
	for (const e of elements) {
		if (!/^\d{1,10}$/.test(e)) return null;
		const n = Number(e);
		if (n > 0xffffffff) return null;
		bornes.push(n);
	}
	return bornes;
}

export type ProblemeFiltreTiers =
	| ProblemeFiltre
	| 'date'
	| 'bornes'
	| 'trop_de_bornes'
	| 'tiers'
	| 'trop_de_tiers'
	| 'tiers_releve';

/** Message d'un problème de filtre, dans la langue courante (catalogue `i18n/`). */
export function messageFiltreTiers(p: ProblemeFiltreTiers): string {
	const cle: Cle = (
		['date', 'bornes', 'trop_de_bornes', 'tiers', 'trop_de_tiers', 'tiers_releve'] as const
	).some((x) => x === p)
		? (`filtre_tiers.${p}` as Cle)
		: (`filtre.${p}` as Cle);
	return traduire(cle, { max: LISTE_MAX });
}

/** Un relevé n'a de période que d'activité ; les lignes ouvertes et la balance âgée ont une date. */
const utiliseDate = (f: FiltreTiers, nature: NatureEditionTiers): boolean =>
	nature === 'balance-agee' || (nature === 'releve' && f.contenu === 'ouvertes');

/**
 * Contrôles de confort du filtre (le serveur valide de toute façon : 400 `requete_invalide`, 422
 * `bornes_invalides`). Aucune règle comptable : seulement la forme des saisies et les tailles de
 * liste du serveur.
 */
export function verifierFiltreTiers(
	f: FiltreTiers,
	nature: NatureEditionTiers
): ProblemeFiltreTiers[] {
	const problemes: ProblemeFiltreTiers[] = [];
	if (utiliseDate(f, nature)) {
		const date = f.date.trim();
		if (date !== '' && !estDateIso(date)) problemes.push('date');
		const comptes = lireListe(f.comptes);
		if (comptes.length > LISTE_MAX) problemes.push('trop_de_comptes');
		else if (!comptes.every((c) => MOTIF_COMPTE.test(c))) problemes.push('comptes');
	} else {
		problemes.push(
			...verifierFiltre(
				{
					exercice: f.exercice,
					du: f.du,
					au: f.au,
					mode: f.mode,
					comptes: f.comptes,
					journaux: f.journaux,
					format: f.format,
					regroupement: 'compte'
				},
				'balance'
			)
		);
	}
	if (nature === 'balance-agee') {
		if (f.bornes.trim() !== '') {
			const bornes = lireBornes(f.bornes);
			if (bornes === null) problemes.push('bornes');
			else if (bornes.length > LISTE_MAX) problemes.push('trop_de_bornes');
		}
	}
	if (nature === 'releve') {
		if (lireUuid(f.tiersReleve) === null) problemes.push('tiers_releve');
	} else if (f.tiers.length > LISTE_MAX) {
		problemes.push('trop_de_tiers');
	} else if (!f.tiers.every((t) => lireUuid(t) !== null)) {
		problemes.push('tiers');
	}
	return problemes;
}

// --- Paramètres --------------------------------------------------------------------------------

/**
 * Chaîne de requête (sans `?`), limitée aux paramètres que le serveur admet pour cette édition
 * (un paramètre inconnu y serait refusé : 400). Valeurs encodées ; `apres` est le curseur reçu de
 * la page précédente.
 */
export function parametresEditionTiers(
	f: FiltreTiers,
	nature: NatureEditionTiers,
	apres: string | null = null
): string {
	if (apres !== null && !curseurOuNul(apres)) throw new TypeError('curseur');
	const p = new URLSearchParams();
	const dire = (cle: string, valeur: string) => {
		if (valeur.trim() !== '') p.set(cle, valeur.trim());
	};
	const liste = (cle: string, valeur: string[]) => {
		if (valeur.length > 0) p.set(cle, valeur.join(','));
	};
	if (utiliseDate(f, nature)) {
		dire('date', f.date);
	} else {
		dire('exercice', f.exercice);
		dire('du', f.du);
		dire('au', f.au);
		liste('journaux', lireListe(f.journaux));
	}
	if (f.mode === 'provisoire') p.set('mode', 'provisoire');
	liste('comptes', lireListe(f.comptes));
	if (nature === 'balance-agee' && f.bornes.trim() !== '') {
		// La saisie part telle quelle dès qu'elle n'est pas vide (même `,` ou `;`) : le serveur
		// tranche (422 `bornes_invalides`), jamais un repli silencieux sur ses bornes par défaut.
		const bornes = lireBornes(f.bornes);
		p.set('bornes', bornes !== null && bornes.length > 0 ? bornes.join(',') : f.bornes.trim());
	}
	if (nature === 'balance' && f.format !== 6) p.set('format', String(f.format));
	if (nature === 'releve') p.set('contenu', f.contenu);
	else liste('tiers', f.tiers);
	if (apres !== null) p.set('apres', apres);
	return p.toString();
}

/**
 * Filtre figé pour lire les pages suivantes : les valeurs que le serveur a retenues par défaut
 * (date du jour du dossier, exercice, bornes) y sont écrites en toutes lettres, de sorte que toutes
 * les pages portent sur la même édition même si le jour du dossier change entre deux lectures.
 */
export function figerFiltre(f: FiltreTiers, e: EditionTiers): FiltreTiers {
	const fige = { ...f, tiers: [...f.tiers] };
	if (e.nature === 'balance-agee') {
		fige.date = e.edition.au;
		fige.bornes = e.edition.bornes.join(',');
	} else if (e.nature === 'releve' && e.edition.contenu === 'ouvertes') {
		fige.date = e.edition.au;
	} else {
		fige.exercice = e.edition.exercice ?? f.exercice;
		fige.du = e.edition.du;
		fige.au = e.edition.au;
	}
	return fige;
}

/**
 * Paramètres d'adresse de la page des éditions de tiers ouverte sur le relevé de compte d'un tiers
 * (`editions-tiers/?` + `cabinet=…&dossier=…&edition=releve&tiers=…`). Les identifiants sont
 * revérifiés (`lireUuid`) avant de former la chaîne ; `null` si l'un d'eux n'est pas un UUID.
 * Aucun nom de tiers n'y entre.
 */
export function requeteLienReleveTiers(
	cabinet: string,
	dossier: string,
	tiers: string
): string | null {
	const c = lireUuid(cabinet);
	const d = lireUuid(dossier);
	const t = lireUuid(tiers);
	if (c === null || d === null || t === null) return null;
	return `cabinet=${c}&dossier=${d}&edition=releve&tiers=${t}`;
}

// --- Appels ------------------------------------------------------------------------------------

const base = (cabinet: Uuid, dossier: Uuid) =>
	`/api/cabinets/${cabinet}/dossiers/${dossier}/editions-tiers`;

function chemin(
	cabinet: Uuid,
	dossier: Uuid,
	nature: NatureEditionTiers,
	f: FiltreTiers,
	apres: string | null
): string {
	const requete = parametresEditionTiers(f, nature, apres);
	let route: string = nature;
	if (nature === 'releve') {
		const tiers = lireUuid(f.tiersReleve);
		if (tiers === null) throw new TypeError('tiers');
		route = `releves/${tiers}`;
	}
	return `${base(cabinet, dossier)}/${route}${requete === '' ? '' : `?${requete}`}`;
}

export function lireBalanceAgee(
	api: ClientApi,
	c: Uuid,
	d: Uuid,
	f: FiltreTiers,
	apres: string | null = null
): Promise<BalanceAgee> {
	return api.lire(chemin(c, d, 'balance-agee', f, apres), estBalanceAgee);
}

export function lireGrandLivreAuxiliaire(
	api: ClientApi,
	c: Uuid,
	d: Uuid,
	f: FiltreTiers,
	apres: string | null = null
): Promise<GrandLivreAuxiliaire> {
	return api.lire(chemin(c, d, 'grand-livre', f, apres), estGrandLivreAuxiliaire);
}

export function lireBalanceAuxiliaire(
	api: ClientApi,
	c: Uuid,
	d: Uuid,
	f: FiltreTiers,
	apres: string | null = null
): Promise<BalanceAuxiliaire> {
	return api.lire(chemin(c, d, 'balance', f, apres), estBalanceAuxiliaire);
}

export function lireReleve(
	api: ClientApi,
	c: Uuid,
	d: Uuid,
	f: FiltreTiers,
	apres: string | null = null
): Promise<Releve> {
	return api.lire(chemin(c, d, 'releve', f, apres), estReleve);
}

/** Lit une page de l'édition demandée (`apres` : curseur de la page précédente). */
export async function lireEditionTiers(
	api: ClientApi,
	c: Uuid,
	d: Uuid,
	nature: NatureEditionTiers,
	f: FiltreTiers,
	apres: string | null = null
): Promise<EditionTiers> {
	switch (nature) {
		case 'balance-agee':
			return { nature, edition: await lireBalanceAgee(api, c, d, f, apres) };
		case 'grand-livre':
			return { nature, edition: await lireGrandLivreAuxiliaire(api, c, d, f, apres) };
		case 'balance':
			return { nature, edition: await lireBalanceAuxiliaire(api, c, d, f, apres) };
		case 'releve':
			return { nature, edition: await lireReleve(api, c, d, f, apres) };
	}
}
