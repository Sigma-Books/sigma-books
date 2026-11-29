// Action sensible sur un tiers (fusion, rupture de fusion, anonymisation) : déroulement en deux
// temps (saisie, puis confirmation explicite), requête sous `executerSensible` (session fraîche,
// reprise unique), relecture de la fiche. Module pur (dépendances injectées), testé sous
// `node --test` ; l'écran n'en est que l'affichage.
//
// Le serveur décide de tout : l'interface ne devine ni les conditions ni les droits, elle affiche
// son refus. Garanties : une seconde demande pendant la première est ignorée ; une action jamais
// rejouée seule (réponse 2xx illisible : « peut-être faite ») ; un contrôleur détruit n'écrit plus.

import { ErreurApi } from './api/erreurs.ts';
import type { IssueSensible } from './fraicheur.ts';
import { actionPossiblementFaite } from './tiers.ts';

export type PhaseAction = 'saisie' | 'confirmation' | 'fait';

/** Ce que l'écran affiche. Un nouvel objet à chaque changement. */
export interface VueAction<T> {
	phase: PhaseAction;
	enCours: boolean;
	erreur: ErreurApi | null;
	/** La ré-authentification demandée n'a pas eu lieu : rien n'a été envoyé. */
	reauthAnnulee: boolean;
	/** Réponse 2xx illisible : l'action a peut-être eu lieu. */
	incertaine: boolean;
	resultat: T | null;
}

export interface DependancesAction<T> {
	/** La requête, avec les saisies du moment. */
	executer(): Promise<T>;
	executerSensible<U>(travail: () => Promise<U>): Promise<IssueSensible<U>>;
	/** Relit la fiche (ne doit pas faire échouer l'action si elle échoue). */
	actualiser(): Promise<void>;
}

export class ActionSensible<T> {
	vue: VueAction<T> = {
		phase: 'saisie',
		enCours: false,
		erreur: null,
		reauthAnnulee: false,
		incertaine: false,
		resultat: null
	};

	private actif = true;
	private readonly d: DependancesAction<T>;
	private readonly surChangement: () => void;

	constructor(d: DependancesAction<T>, surChangement: () => void) {
		this.d = d;
		this.surChangement = surChangement;
	}

	private maj(partiel: Partial<VueAction<T>>): void {
		if (!this.actif) return;
		this.vue = { ...this.vue, ...partiel };
		this.surChangement();
	}

	detruire(): void {
		this.actif = false;
	}

	/** Premier temps franchi : passe à la confirmation. */
	preparer(): void {
		if (this.vue.enCours || this.vue.phase === 'fait') return;
		this.maj({ phase: 'confirmation', erreur: null, reauthAnnulee: false, incertaine: false });
	}

	/** Retour à la saisie, sans rien envoyer. */
	retour(): void {
		if (this.vue.enCours) return;
		this.maj({ phase: 'saisie', erreur: null, reauthAnnulee: false });
	}

	/** Second temps : envoie l'action. Ignoré hors confirmation ou si une demande est en cours. */
	async confirmer(): Promise<void> {
		if (this.vue.enCours || !this.actif || this.vue.phase !== 'confirmation') return;
		this.maj({ enCours: true, erreur: null, reauthAnnulee: false, incertaine: false });
		try {
			const issue = await this.d.executerSensible(() => this.d.executer());
			if (!this.actif) return;
			if (!issue.fait) {
				this.maj({ reauthAnnulee: true });
				return;
			}
			this.maj({ phase: 'fait', resultat: issue.valeur });
			await this.actualiser();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			if (actionPossiblementFaite(e)) {
				this.maj({ phase: 'fait', incertaine: true, resultat: null });
				await this.actualiser();
			} else {
				this.maj({ erreur: e, phase: 'saisie' });
			}
		} finally {
			this.maj({ enCours: false });
		}
	}

	private async actualiser(): Promise<void> {
		try {
			await this.d.actualiser();
		} catch {
			// La fiche se relira à la prochaine visite ; l'action, elle, est faite.
		}
	}

	/** Une autre action : retour à la saisie. */
	recommencer(): void {
		this.maj({
			phase: 'saisie',
			erreur: null,
			reauthAnnulee: false,
			incertaine: false,
			resultat: null
		});
	}
}
