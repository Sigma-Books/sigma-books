<!-- Navigation entre les écrans de saisie d'un dossier (saisie, brouillard, à valider, à justifier, écritures validées, éditions, éditions de tiers, lettrage, échéancier, trésorerie, relevés, rapprochement, intégrité, alertes). -->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ROLES_INTEGRITE } from '#lib/api/integrite.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { ROLES_SAISIE } from '#lib/contexte-dossier.ts';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		actif:
			| 'saisie'
			| 'brouillard'
			| 'file-validation'
			| 'justification'
			| 'ecritures'
			| 'editions'
			| 'editions-tiers'
			| 'tiers'
			| 'lettrage'
			| 'echeancier'
			| 'tresorerie'
			| 'releves'
			| 'rapprochement'
			| 'integrite'
			| 'alertes'
			| 'parametres';
		/** Rôle du membre : l'onglet Intégrité est masqué sans accès (le serveur décide, §20). */
		role?: string;
	}

	let { cabinet, dossier, actif, role }: Props = $props();
	const avecIntegrite = $derived(role === undefined || ROLES_INTEGRITE.includes(role));
	/** Mouvements à justifier : administrateur, valideur, collaborateur (`CreerDemandeClient` ; le serveur décide). */
	const avecJustification = $derived(role === undefined || ROLES_SAISIE.includes(role));
</script>

<nav class="onglets" aria-label="Écrans du dossier">
	<ul>
		<li>
			<a
				href={resolve(`saisie/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'saisie' ? 'page' : undefined}
			>
				Saisie
			</a>
		</li>
		<li>
			<a
				href={resolve(`brouillard/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'brouillard' ? 'page' : undefined}
			>
				Brouillard
			</a>
		</li>
		<li>
			<a
				href={resolve(`file-validation/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'file-validation' ? 'page' : undefined}
			>
				À valider
			</a>
		</li>
		{#if avecJustification}
			<li>
				<a
					href={resolve(`justification/?cabinet=${cabinet}&dossier=${dossier}`)}
					aria-current={actif === 'justification' ? 'page' : undefined}
				>
					À justifier
				</a>
			</li>
		{/if}
		<li>
			<a
				href={resolve(`ecritures/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'ecritures' ? 'page' : undefined}
			>
				Écritures validées
			</a>
		</li>
		<li>
			<a
				href={resolve(`editions/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'editions' ? 'page' : undefined}
			>
				Éditions
			</a>
		</li>
		<li>
			<a
				href={resolve(`editions-tiers/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'editions-tiers' ? 'page' : undefined}
			>
				Éditions de tiers
			</a>
		</li>
		<li>
			<a
				href={resolve(`tiers/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'tiers' ? 'page' : undefined}
			>
				Tiers
			</a>
		</li>
		<li>
			<a
				href={resolve(`lettrage/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'lettrage' ? 'page' : undefined}
			>
				Lettrage
			</a>
		</li>
		<li>
			<a
				href={resolve(`echeancier/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'echeancier' ? 'page' : undefined}
			>
				Échéancier
			</a>
		</li>
		<li>
			<a
				href={resolve(`tresorerie/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'tresorerie' ? 'page' : undefined}
			>
				Trésorerie
			</a>
		</li>
		<li>
			<a
				href={resolve(`releves/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'releves' ? 'page' : undefined}
			>
				Relevés
			</a>
		</li>
		<li>
			<a
				href={resolve(`rapprochement/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'rapprochement' ? 'page' : undefined}
			>
				Rapprochement
			</a>
		</li>
		{#if avecIntegrite}
			<li>
				<a
					href={resolve(`integrite/?cabinet=${cabinet}&dossier=${dossier}`)}
					aria-current={actif === 'integrite' ? 'page' : undefined}
				>
					Intégrité
				</a>
			</li>
		{/if}
		<li>
			<a
				href={resolve(`alertes/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'alertes' ? 'page' : undefined}
			>
				Alertes
			</a>
		</li>
		<li>
			<a
				href={resolve(`parametres-fiscaux/?cabinet=${cabinet}&dossier=${dossier}`)}
				aria-current={actif === 'parametres' ? 'page' : undefined}
			>
				Paramètres fiscaux
			</a>
		</li>
		<li>
			<a href={resolve(`dossier/?cabinet=${cabinet}&dossier=${dossier}`)}>Retour au dossier</a>
		</li>
	</ul>
</nav>

<style>
	.onglets ul {
		display: flex;
		flex-wrap: wrap;
		gap: var(--espace-1) var(--espace-4);
		list-style: none;
		margin: 0 0 var(--espace-4);
		padding: 0;
		border-bottom: 1px solid var(--couleur-separateur);
	}

	a {
		display: inline-flex;
		align-items: center;
		min-height: var(--cible-min);
		text-decoration: none;
		border-bottom: 3px solid transparent;
	}

	a[aria-current='page'] {
		color: var(--couleur-texte);
		font-weight: 600;
		border-bottom-color: var(--couleur-accent);
	}
</style>
