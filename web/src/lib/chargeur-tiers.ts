// Liste des tiers lue page par page (curseur de l'API, jamais « tout charger » d'un coup). Module
// pur (dépendances injectées), testé sous `node --test` ; l'écran n'en est que l'affichage.
//
// Garanties : une demande pendant une lecture en cours est ignorée ; un tiers déjà reçu n'est pas
// doublé (un curseur rejoué par une reprise réseau ne duplique rien) ; une erreur garde ce qui est
// déjà chargé et permet de réessayer ; un chargeur détruit (écran quitté, autre dossier) n'écrit
// plus rien.

import { ErreurApi } from './api/erreurs.ts';
import type { EnteteTiers, PageTiers } from './api/tiers.ts';

export interface VueChargeur {
	tiers: EnteteTiers[];
	/** Curseur de la page suivante, `null` en fin de liste. */
	suite: string | null;
	enCours: boolean;
	erreur: ErreurApi | null;
}

export interface DependancesChargeur {
	/** Lit la page qui suit le curseur `apres` (`null` : la première). */
	lirePage(apres: string | null): Promise<PageTiers>;
}

export class ChargeurTiers {
	vue: VueChargeur;

	private actif = true;
	private readonly d: DependancesChargeur;
	private readonly surChangement: () => void;

	/** `premiere` : la première page, déjà lue par le chargement de l'écran. */
	constructor(d: DependancesChargeur, surChangement: () => void, premiere?: PageTiers) {
		this.d = d;
		this.surChangement = surChangement;
		this.vue = {
			tiers: premiere?.tiers ?? [],
			suite: premiere?.suite ?? null,
			enCours: false,
			erreur: null
		};
	}

	private maj(partiel: Partial<VueChargeur>): void {
		if (!this.actif) return;
		this.vue = { ...this.vue, ...partiel };
		this.surChangement();
	}

	detruire(): void {
		this.actif = false;
	}

	/** Vrai s'il reste des pages à lire. */
	get aSuite(): boolean {
		return this.vue.suite !== null;
	}

	/** Lit la page suivante (ou la première, si aucune n'a été fournie). */
	async charger(): Promise<void> {
		if (this.vue.enCours || !this.actif) return;
		const apres = this.vue.suite;
		if (apres === null && this.vue.tiers.length > 0) return;
		this.maj({ enCours: true, erreur: null });
		try {
			const page = await this.d.lirePage(apres);
			const connus = new Set(this.vue.tiers.map((t) => t.id));
			this.maj({
				tiers: [...this.vue.tiers, ...page.tiers.filter((t) => !connus.has(t.id))],
				suite: page.suite,
				enCours: false
			});
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			this.maj({ erreur: e, enCours: false });
		}
	}
}
